# GUI Style and Texts

Part of [index.md](index.md) (§11–§13). Normative status, reference dataset (§0.2), and notation (§0.3): [index.md](index.md). Images are mockups, not normative.

## 11. Theming and System Integration

Binding token and prohibition rules for QML are in [verfassung.md](verfassung.md) (`V-01`–`V-08`).

### 11.1 Colors

- Only `Kirigami.Theme` (`V-01`, `V-02`). Kirigami components set color sets themselves (`View` for lists/forms, `Window` for pages, `Header` for header bars).
- Semantics per HIG: `highlightColor` (selection), `neutralTextColor`/`neutralBackgroundColor` (warning, non-default), `negativeTextColor`/`negativeBackgroundColor` (error, overdue, dangerous action, Danger Zone), `positiveTextColor` (only icons/accents for ok). Status text otherwise `textColor` (contrast, §6.2).
- Light/dark and accent color follow the Plasma color scheme. Screenshots in Breeze and Breeze Dark (U16); High Contrast and RTL are checked by a human (AC-M6-09-7).

### 11.2 Typography, Spacing, Animation

- System font and `Kirigami.Theme.*Font` (`V-03`); headings only `Kirigami.Heading`; monospace (`fixedWidthFont`) for paths, commands, logs, rules, passphrases; helper texts `smallFont`.
- Spacing via `Kirigami.Units.*` (`V-07`): related items `smallSpacing`, groups `largeSpacing`, toolbar `mediumSpacing`, page margins `largeSpacing`, fixed sizes in `gridUnit`. Icons: toolbar/lists without subtitle `iconSizes.smallMedium`, lists with subtitle `iconSizes.medium`, menus `iconSizes.small`.
- Animations only with `Kirigami.Units.*Duration`.
- RTL: layouts via anchors/Qt layouts, directional icons `-rtl`; a human inspects the screens with `LANGUAGE=ar_AR` (M6-S09, AC-M6-09-7); `just verify` does not generate screenshots for it.

### 11.3 Icons

- Theme names only, no bundled pixmaps (HIG). All used names present in the Breeze theme **[verified: reference system]**: `alarm-symbolic`, `application-menu`, `backup`, `chronometer`, `dashboard-show`, `dialog-password`, `document-edit`, `document-export`, `document-print`, `document-revert`, `drive-harddisk`, `drive-removable-media`, `edit-copy`, `edit-delete`, `edit-find`, `emblem-important`, `emblem-ok-symbolic`, `folder`, `folder-cloud`, `folder-sync`, `media-playback-pause`, `media-playback-start`, `network-connect`, `network-disconnect`, `network-server`, `object-locked`, `process-stop`, `security-high`, `state-error`, `state-information`, `state-offline`, `state-ok`, `state-pause`, `state-sync`, `state-warning`, `user-home`, `utilities-terminal`, `vcs-diff`, `view-history`, `view-preview`.
- Fixed meanings: `state-ok` only for the backup status "Backed up"; "Reachable" = `network-connect`, "Kit present" and "Strong password" = `security-high`, "Keep" in previews = `emblem-ok-symbolic`.
- **App icon:** custom colored icon in Breeze style (SVG, colored from 32 px, 48 px grid), CC-BY-SA-4.0 ([decisions.md](../decisions.md) (Name and License)). Tray icon monochrome (16/22 px). Only custom graphics.

### 11.4 System Integration

| Topic | Implementation |
| --- | --- |
| File/folder selection | KDE file dialog (portal), start `~`, local paths only |
| Open folder | `Qt.openUrlExternally(file://…)` → Dolphin |
| Missing programs | package name and `sudo apt install <package>` to copy; `appstream://<id>` → Discover only for packages with an AppStream component |
| System Settings | open Autostart and Notifications modules directly **[verified (M0-S11): `kcm_autostart`, `kcm_notifications`]** |
| Sleep | inhibit via portal visible in Plasma (F9) |
| Task Manager | percentage during manually started run (FR-54, P2) |

## 12. Texts

### 12.1 Style

- Formulate neutrally; in German, where a form of address is unavoidable, use the formal *Sie* as in KDE translations (U10).
- EN: *Title Case* for buttons, menu items, tabs, window/page titles; *Sentence case* for sentences, labels, checkboxes, radios, tooltips, status messages, placeholders.
- Buttons: imperative with verb ("Back Up Now", "Create Kit"), no "OK/Yes/No" for decisions; dialog titles with verb or as a question ("Release Lock?").
- "…" only when further input is needed before taking effect; button with popup menu with "▾".
- Units spelled out ("4 minutes 12 seconds"); abbreviations only when space is tight (lists, tray). Numbers/sizes via locale. Plurals via `i18ncp`. Plan for 50% text expansion.
- In simple mode, no restic words: "Clean up" instead of `prune`, "Verify" instead of `check`, "Exception" instead of negation, "Lock" instead of `restic lock`; restic terms in parentheses only in expert mode. "Snapshot" stays (glossary).
- **Source language of strings (msgid) is English**; German comes from `po/de/kestic.po` in Standard German (with Eszett, German quotation marks `„…“`, and `%1 %`, U11). The variants `de_CH` and `de_LI` are generated at build time via `msgfilter` (`ss` instead of Eszett, `«…»`, and `%1%`).
- Glossary fidelity: "Progress view" (not "Job"), "Add to Exclude Rules" (not "Ignore"), "Create Kit" (not "generate"), "Back Up Now" (not "Start backup"), "Password store" (KWallet or Secret Service), "System Tray" (Plasma term for the status icon area, not for a settings section), "Run" (not "Task"). **Settings:** Per KDE standard action, the menu item is called "Configure Kestic…" (DE «Kestic einrichten…»), and the window carries the same title; in the prose of this spec it is called "Settings".

### 12.2 Key Texts (msgid EN / DE)

| Key | EN (msgid) | DE |
| --- | --- | --- |
| nav.overview | Overview | Übersicht |
| nav.snapshots | Snapshots | Snapshots |
| nav.backups | Backups | Backups |
| nav.destinations | Destinations | Ziele |
| nav.history | History | Verlauf |
| action.backup_now | Back Up Now | Jetzt sichern |
| action.backup_all_now | Back Up All Now | Alle jetzt sichern |
| action.pause | Pause | Pausieren |
| action.resume | Resume | Fortsetzen |
| action.restore_selection | Restore Selection… | Auswahl wiederherstellen… |
| action.restore_now | Restore Now | Jetzt wiederherstellen |
| action.new_backup | New Backup… | Neues Backup… |
| action.add_destination | Add Destination… | Ziel hinzufügen… |
| action.cancel_run | Cancel | Abbrechen |
| action.show_command | Show Command | Befehl anzeigen |
| action.copy_command | Copy Command | Befehl kopieren |
| action.copy_shell_environment | Copy Shell Environment | Shell-Umgebung kopieren |
| shell_environment.session_note | Paste into a new terminal session of its own. | In eine eigene, neue Terminal-Sitzung einfügen. |
| action.create_kit | Create Recovery Kit… | Wiederherstellungs-Kit erzeugen… |
| action.update_saved_password | Update Saved Password… | Gespeichertes Passwort aktualisieren… |
| action.release_lock | Release Lock… | Sperre aufheben… |
| action.add_to_excludes | Add to Exclude Rules… | Zu Ausschluss-Regeln hinzufügen… |
| action.quit_daemon | Quit Kestic… | Kestic beenden… |
| action.remove_backup | Remove from Kestic… | Aus Kestic entfernen… |
| action.configure | Configure Kestic… | Kestic einrichten… |
| danger.title | Danger Zone | Gefahrenbereich |
| danger.delete_backup | Delete Backup Completely… | Backup komplett löschen… |
| status.all_ok | All data backed up | Alle Daten gesichert |
| status.n_waiting | %1 of %2 backups waiting | %1 von %2 Backups wartet/warten |
| status.overdue | Overdue for %1 days | Überfällig seit %1 Tagen |
| quit.confirm | Scheduled backups will not run until Kestic is started again. | Geplante Backups laufen erst wieder, wenn Kestic gestartet ist. |
| close.hint | Kestic keeps backing up in the background. | Kestic sichert weiter im Hintergrund. |
| kit.stored | Recovery kit stored safely | Wiederherstellungs-Kit sicher aufbewahrt |

For "Waiting" reasons see §6.3. Full texts emerge with the screens (M1-S16); this set is binding for terms.

### 12.3 Destructive Actions (NFR-08, AC-M6-09-1, HIG)

![dialogs b light](assets/kestic-dialogs-b-light.png)

Undo only where it genuinely brings everything back; everything else with preview and confirmation.

| Action | Pattern |
| --- | --- |
| Remove folder from exclude list, filter, rule in editor | reversible in editor until saved; no dialog |
| **Remove backup from Kestic** (FR-56; configuration gone, snapshots and metadata stay in destination) | `PromptDialog` "Remove 'Photos' from Kestic?" – "The configuration will be removed; the 12 snapshots remain on 'USB-Disk'. The backup can be brought back via 'Take over backups from this destination'." `[Remove from Kestic]` `[Cancel]` (AC-M1-19-2). No undo |
| **Remove destination** | no undo: `PromptDialog` "Remove destination 'Old-Disk'?" – "The saved password will be deleted from the password store. The data remains on the destination and is afterwards readable only with the password or recovery kit." `[Remove Destination]` `[Cancel]` |
| Save retention that removes snapshots (P10) | `PromptDialog` with preview (`StartRetentionPreview` / `forget --dry-run`: count and list of snapshots to remove) |
| Enable/change clean-up schedule; "Run Maintenance Now…" / "Apply Retention Now…" (`AC-M15-747-1`) | `Kirigami.Dialog` with dry-run preview (`PreviewDestinationMaintenance` / `prune --dry-run --no-lock`: data blocks to remove/keep and space to free; `RunMaintenanceDialog` also shows pending retention count and schedule summary), `[Show Command]`, and `[Cancel]` as default focus |
| Restore with overwrite | mandatory preview in dialog, button "Overwrite and Restore" |
| Regenerate kit, remove key (F7) | `PromptDialog` with consequence ("The previous kit will become invalid.") |
| Danger Zone: delete backup completely (FR-48, P3) | only in the separated section at the bottom of the page; preview of snapshots; confirmation by typing the backup name |

- **Button order by platform:** Dialogs with Cancel and a confirming button assign a `DialogButtonBox` role to the confirming button (Qt `AcceptRole`, Cancel `RejectRole`); the platform orders them (KDE: Confirm left of Cancel). The spec writes `[Confirm]` `[Cancel]` in KDE order; on other platforms it reverses. Wizards stand on their own: `[Back]` `[Next]` `[Cancel]` at the trailing edge. Cancel remains the default button on every destructive prompt.
- For all `PromptDialog`s: consequence in text, button with concrete verb in negative style, icon `edit-delete` where data disappears, **Cancel is default** (Enter/Escape cancels).
- **Terminology:** "remove" affects only the configuration in Kestic (backup, destination, rule; snapshots or repo remain, FR-56); "delete completely" removes data in the destination and appears only in the Danger Zone (FR-48). Remove has a confirmation dialog with clear consequence, without preview and without undo.

## 13. Keyboard and Accessibility (NFR-09, P28)

### 13.1 Keyboard Shortcuts

Standard actions via `KStandardShortcut`; shortcuts never function-key-only (HIG), F-keys only additionally; no Meta shortcuts. All shortcuts changeable under "Configure Shortcuts…" (editor post-MVP, [nach-mvp.md](../milestones/nach-mvp.md)); "Handbook" (F1) opens the handbook (AC-M6-13-3).

| Action | Shortcut |
| --- | --- |
| New Backup | Ctrl+N |
| Search | Ctrl+F |
| Refresh | Ctrl+R (additionally F5) |
| Configure Kestic (Settings) | Ctrl+Shift+, |
| Handbook | F1 (standard) |
| Navigation destinations 1–5 | Alt+1 … Alt+5 |
| Back | Alt+← |
| Rename | F2 (additionally ⋮ "Rename…") |
| Back Up Now (selected backup = the one shown in backup detail; without an open backup, e.g. on Overview or list, no effect) | Ctrl+Shift+B (U12) |
| Close Window | Ctrl+W, Ctrl+Q (both GUI only, §13.2) |

### 13.2 Closing the Window vs. Quitting Kestic (U9)

Ctrl+Q and the window close button terminate the **GUI**; the daemon keeps running (separate process, [architecture.md](../architecture.md) ("Components and Execution")). Notice once on first close (§10.2) and permanently in Settings and handbook. Touches K1.

### 13.3 Accessibility

- Every interactive element with `Accessible.name`; icon-only buttons with text (`display: IconOnly`) and tooltip, also on keyboard focus (HIG). Status icons with `Accessible.description` = status text.
- Complete tab order, sensible default focus (e.g. "Back Up Now" in backup detail, first field in wizard), focus ≠ selection, context menu via Menu key / Shift+F10.
- A list is a single tab stop across the entire app: Tab lands on its current item (the first item initially), Up/Down, Home/End, and Page Up/Down move within, Space toggles a checkbox, Enter opens, the next Tab or Shift+Tab leaves the list; Esc remains "one level back" (AC-M4-01-7). Exceptions are the backup cards in "Overview" (a card grid, not a list), the cards of a run's commands, and the destination type cards; each card is its own tab stop. Likewise not lists are button rows and form rows (breadcrumb, path bar, weekdays, filter chips by kind in Compare and Preview, cloud service selection, exclude rule rows, environment variable rows, known-network checkboxes). A context menu opens on right mouse button press at the pointer position and is never the only path to an action (HIG).
- No information conveyed solely by color (distinct icons per state, §6.2), solely in tooltip, or solely in `showPassiveNotification`; no duplicate labels in one window.
- Progress with `Accessible.role: ProgressBar` and text value.
- Acceptance per screen (M6-S09): keyboard traversal, Orca reads status, High Contrast and RTL inspected manually (AC-M6-09-7).
