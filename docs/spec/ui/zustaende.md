# GUI States

Part of [index.md](index.md) (§6). Normative status, reference dataset, and notation: [index.md](index.md) §0. Images are mockups, not normative.

## 6. States

### 6.1 Blocking States (Status Bar)

![blocked light](assets/kestic-blocked-light.png)

The GUI checks at startup (self-test) and continuously, **in this order**. The first unmet condition appears as an `InlineMessage` (Error, `position: Header`) in the status bar above the tabs, with an action. While it persists, affected actions are disabled (tooltip states the reason); displays from the last known state remain readable and are marked as "As of n minutes ago".

| # | State | Text (EN) | Action | Affected |
| --- | --- | --- | --- | --- |
| 1 | No connection to background service (D-Bus) | "The background service is not running. Scheduled backups will not run." | `[Start Background Service]` | everything |
| 2 | Password store locked or unreachable ([architecture.md](../architecture.md) ("Secrets"), M6-S11) | "The password store (KWallet) is locked. Kestic cannot access destinations." | `[Unlock…]` (triggers the KWallet prompt) | runs, restore, connection tests |
| 3 | restic missing or older than 0.18.0 (NFR-05, FR-33) | "restic 0.16.4 is too old; Kestic requires at least 0.18.0." | `[Download restic…]` (download only after click, P23), `[Settings]` | runs, restore, wizard from step 3 |

Non-blocking, also in the status bar (Warning or Information, one line): **global pause** ("Schedules paused since 13:00, until 15:00" `[Resume]`), **metadata pending** (FR-49). The wizard checks 1–3 before step 3 and shows the same notice.

### 6.2 Backup States

One mapping for window, tray, and notification. Always icon **and** text, color only additionally (HIG). Text in lists as a second line, never icon only.

| State | Text DE / EN | Icon (Breeze) | Icon color (`Kirigami.Theme`) | Notification |
| --- | --- | --- | --- | --- |
| ok | Gesichert · vor 2 Stunden / Backed up · 2 hours ago | `state-ok` | positive | no |
| running | Sichert · 42 % / Backing up · 42%; while restic searches files: Sichert · Dateien werden durchgesehen / Backing up · looking through files ([restic-integration.md](../restic-integration.md) "Progress During Backup") | `state-sync` | highlight | progress view (FR-53) |
| pending | Wartet: ‹Grund› / Waiting: ‹reason› (§6.3) | `chronometer` | text | no (alert only when overdue) |
| warning: unreadable files (Exit 3) | Gesichert – bis auf 2 Dateien, die Kestic nicht lesen durfte. / Backed up – except 2 files that Kestic could not read. | `state-warning` | neutral | yes (F3) |
| warning: partial success (F4) | Gesichert, Aufbewahrung nicht ausgeführt / Backed up, retention not applied | `state-warning` | neutral | yes |
| error | Fehlgeschlagen: ‹Ursache› / Failed: ‹cause› | `state-error` | negative | yes |
| overdue | Überfällig seit 3 Tagen / Overdue for 3 days | `alarm-symbolic` | negative | yes |
| snapshot missing in destination (the snapshot of the last success is missing in the last read snapshot list, AC-M6-42-1; takes precedence over "Overdue"; "Paused", "Waiting", and "unavailable" take precedence over it) | Letzter Snapshot fehlt im Ziel. Das Ziel wurde ausserhalb von Kestic verändert. Kestic sichert beim nächsten Lauf neu. / Latest snapshot missing from the destination. The destination was changed outside Kestic. Kestic backs up again on the next run. · [Back Up Now]; followed by «Neuester Snapshot im Ziel: vor 9 Tagen» / "Newest snapshot in the destination: 9 days ago", without time if none remain | `state-warning` | neutral | no; counts as "warning" in overall status, tray yellow |
| paused | Pausiert seit 13:00 (bis 15:00) / Paused since 13:00 (until 15:00) | `state-pause` | text | no |
| cancelled | Abgebrochen / Cancelled | `process-stop` | text | no |
| interrupted | Unterbrochen (Ruhezustand) / Interrupted (sleep) | `state-offline` | text | no; next run catches up |
| never run | Noch nicht gesichert / Not backed up yet | `state-information` | text | no |
| manual only | Nur manuell · zuletzt vor 5 Tagen / Manual only · last 5 days ago | `state-information` | text | no |
| manual only, last success older than the "Manual only: notice after" threshold (§9.6 in [ablaeufe.md](ablaeufe.md)) | Seit 9 Tagen nicht gesichert / Not backed up for 9 days | `state-information` | text | no; never "overdue", counts as "manual only" in overall status |
| manual only, source or destination unavailable | Nur manuell · Ziel nicht erreichbar / Manual only · Destination unreachable | `state-information` | text | no; "Back Up Now" disabled with reason (FR-30). A "manual only" backup never becomes due and therefore never "waits" (Decision 2026-11-20) |
| removable drive unplugged (without UUID mismatch, `#708`) | Laufwerk nicht eingesteckt / Drive not plugged in (for `ManualOnly`: Nur manuell · Laufwerk nicht eingesteckt / Manual only · Drive not plugged in) | `drive-removable-media` | text | no (never "overdue") |
| removable drive unplugged ≥ reminder threshold (non-manual, unpaused, without UUID mismatch, `#706`, `#708`) | Laufwerk seit 14 Tagen nicht eingesteckt / Drive not plugged in for 14 days | `drive-removable-media` | text | yes: calm `UnpluggedReminder` (max once every 7 days; never "overdue") |

- **Selected row in lists** (Backups, Destinations, History): text in `highlightedTextColor`, no extra color wash over the content; focus is a frame (Decision 2026-11-20, M3 acceptance finding: light selection in dark theme was unreadable).
- **Status text always in `textColor`**, only the icon is colored: `neutralTextColor` and `negativeTextColor` achieve less than 4.5:1 contrast on light Breeze background (estimated; verified with Breeze High Contrast, AC-M6-09-7). `disabledTextColor` only for actually disabled elements.
- All icons present in the Breeze theme.
- **Overall status** (Overview, Tray) = worst individual status: blocked > error > overdue > destination problems > warning > running > waiting > paused > interrupted > cancelled > never run > manual only = ok. Headline destination problems (saved password rejected, failed maintenance or check, or a stale lock; missing recovery kit excluded) map to the warning visual (`state-warning` / neutral in Overview; `Active` + `state-warning` in Tray, `AC-M19-875-1`). Exception for the tray: a run or a pause forces at least `Active`; for "paused + waiting" the overlay shows "paused" (§10.1). Text states the count: "All data backed up · last today 12:00" only when **all** backups are ok, with the oldest of the last successes (since then all data has been backed up; "today"/"yesterday" + time, otherwise date + time); otherwise e.g. "1 backup failed", "1 destination has a problem" / "%1 destinations have a problem", "1 backup needs attention" / "%1 backups need attention" (any warning, including "Latest snapshot missing from the destination"; a warning does not always come from a run, so the heading does not name a run, the card states the reason), "1 of 3 backups waiting".
- Relative times ("2 hours ago"), tooltip with absolute date in locale format (`Qt.locale()`).

### 6.3 Reasons for "Waiting" ([domain-model.md](../domain-model.md), AC-M3-02-1)

| Reason (code) | DE | EN |
| --- | --- | --- |
| `on_battery` | Wartet: am Strom | Waiting: AC power |
| `no_network` | Wartet: Netzwerk | Waiting: network |
| `metered` | Wartet: keine getaktete Verbindung | Waiting: unmetered connection |
| `wrong_network` | Wartet: erlaubtes Netzwerk | Waiting: allowed network |
| `source_unavailable` | Wartet: Quelle nicht verfügbar | Waiting: source unavailable |
| `destination_unreachable` | Wartet: Ziel nicht erreichbar | Waiting: destination unreachable |
| `queue` | Wartet: anderer Lauf auf diesem Ziel | Waiting: another run on this destination |
| `backoff` | Wartet: nächster Versuch um 14:20 | Waiting: next attempt at 2:20 PM |

- Pattern: "Wartet: ‹was fehlt›" / "Waiting: ‹what is missing›", consistent across GUI, tray, and history.
- **Precedence for multiple reasons:** source unavailable > destination unreachable > run condition (AC power > network > unmetered > allowed network) > queue > backoff. The first reason is shown; the tooltip lists all. In the "Snapshots" view, only the destination counts (that is where the snapshots live).

### 6.4 Destination States

| State | Text (EN) | Icon |
| --- | --- | --- |
| reachable | Reachable · last checked 5 minutes ago | `network-connect` |
| unreachable | Unreachable (network) | `network-disconnect` |
| drive not plugged in | Drive not plugged in | `drive-removable-media` + text |
| password rejected | Saved password does not match | `state-error` |
| locked | Locked by another run | `object-locked` |
| stale lock (FR-19, P16) | Lock from an interrupted run | `object-locked` + `[Release Lock…]` |
| maintenance running | Maintenance running · 30% | `state-sync` |
| maintenance failed | Maintenance failed: ‹cause› | `state-error` |
| kit missing | No recovery kit | `emblem-important` |
| metadata pending (FR-49) | Backup description will be saved on next contact | `state-information` |

### 6.5 State Matrix per Screen

| Screen | Empty | Loading | Offline / unavailable | Error |
| --- | --- | --- | --- | --- |
| Overview | Welcome + "Set Up First Backup" (§9.1) | `LoadingPlaceholder` on first fetch from daemon | status bar #1 | status bar |
| Backups | `PlaceholderMessage` "No backups yet" + `[New Backup…]` | – (local data) | – | – |
| Snapshots | "No snapshots yet. The first backup has not run yet." + `[Back Up Now]` | `LoadingPlaceholder` "Loading snapshots…" | "Destination unreachable" or **"Plug in drive ‹USB-Disk› to view snapshots"** with icon; last known list grayed with "As of …" | `InlineMessage` Error per §9.4 + `[Retry]` |
| Browse | "This folder is empty in the snapshot" | `LoadingPlaceholder` per folder (lazy) | same as Snapshots | same as Snapshots |
| Search | "No matches for ‹…›" | `BusyIndicator` + `[Cancel]` | same as Snapshots | same as Snapshots |
| Destinations | `PlaceholderMessage` "No destinations yet" + `[Add Destination…]` | – | destination state (§6.4) | destination state |
| History | "No runs yet" | – | – | – |
| Preview (Dry-Run, forget) | "Nothing to back up" or "No snapshot would be removed" | `ProgressBar` + `[Cancel]`; runs with `--no-lock` (P41), so also during a backup on the same destination | "Destination unreachable – preview not possible" | `InlineMessage` Error |
