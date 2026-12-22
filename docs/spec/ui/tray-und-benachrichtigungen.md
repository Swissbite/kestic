# GUI Tray and Notifications

Part of [index.md](index.md) (§10). Normative status, reference dataset (§0.2), and notation (§0.3): [index.md](index.md). Images are mockups, not normative.

## 10. Tray and Notifications

### 10.1 Tray Icon (StatusNotifierItem, K1)

![tray dark](assets/kestic-tray-dark.png)

The mockup also shows "Update restic…"; this entry only exists post-MVP (FR-51).

- **Icon:** monochrome symbol `kestic-symbolic` in the style of Breeze status icons (16/22 px), states via overlay: running, warning, error, overdue, paused. By icon name, not as pixmap. SVG with stylesheet class `ColorScheme-Text` (automatically recolors between light and dark in SNI with its own `IconThemePath`).
- **Registration:** The tray entry always exists as long as the daemon is running; Kestic never hides it itself and offers no option for doing so.
- **SNI status and overlay** follow the overall status (§6.2, worst state wins), with one exception: **A run or a pause forces at least `Active`**, even if the overall status is "waiting" or better (K1, FR-13a, P14). `Passive` = Plasma shows the entry in the expanded area of the System Tray.

| Overall status | SNI status | Overlay |
| --- | --- | --- |
| blocking state (§6.1) | `NeedsAttention` | error |
| error | `NeedsAttention` | error |
| overdue | `NeedsAttention` | overdue (alarm clock) |
| warning (Exit 3, partial success F4) | `Active` | warning |
| running (Backup, Restore, Maintenance) | `Active` | running |
| paused (global or one backup) | `Active` | paused |
| paused + another backup waiting | `Active` | paused |
| waiting | `Passive` | none (reason in tooltip and menu) |
| interrupted | `Passive` | none (next run catches up) |
| cancelled | `Passive` | none |
| never run, manual only, ok | `Passive` | none |

- If a run is active while a worse state exists (e.g. error), the overlay shows the worse state; the run appears in tooltip, menu, and progress view (FR-53).
- **Tooltip:** "Kestic" + overall status + "Next backup: tomorrow 12:00" or "Home folder: 42% · about 4 minutes remaining" (P5).
- **Left click:** `activateRequested` → show or hide main window.
- **Menu** (rendered by tray, static; inapplicable entries disabled, not hidden):
  1. Overall status, e.g. "1 backup failed" (disabled) · active run, e.g. "Backing up Home folder · 42%" · when paused "Paused since 13:00 (until 15:00)" · "Next backup: tomorrow 12:00" (all disabled)
  2. — Back Up Now ► All Backups — one entry per backup (unavailable ones disabled with reason, e.g. "Photos (source unavailable)")
  3. Pause Schedules ► 1 hour · 3 hours · Until tomorrow · Until I resume — or "Resume Schedules" when paused (status "Paused since …")
  4. Cancel Running Backup (disabled when no backup is running; a running restore does not count, it is cancelled in the main window; AC-M4-05-24)
  5. — Create Recovery Kit… (active only when a reachable destination with a valid password lacks a kit, otherwise disabled with reason, §8.2; opens GUI) · Update restic… (post-MVP, FR-51; then active only when an update is available, F20; opens GUI)
  6. — Open Kestic · Restore Files… (active as soon as a destination is configured, any snapshot there can be restored even without a Kestic tag; without destination disabled with reason "Restore Files… (no destination connected)" (from M6-S06 active instead: opens "Connect Existing Backup…", AC-M6-06-6); opens the main window on the "Snapshots" tab like "Open Kestic"; AC-M4-05-24)
  7. — Quit Kestic… (§9.5)
  8. — Version line "Kestic 0.1.0 · a561018": version and short Git hash of the daemon (without known hash only the version), active; clicking opens "About Kestic" in the GUI via the same path as "Open Kestic" (open GUI: signal, otherwise start with `--show-about`). Name and numbers, identical in every language (AC-M1-11-6).

### 10.2 Notifications (U17, FR-55)

- **MVP: The daemon always sends** per F3 (AC-M1-11-4, AC-M3-08-1); the GUI additionally shows the same information as an `InlineMessage`. **P2 (FR-55):** A notification is suppressed only if the main window is active **and** shows the exact affected page (e.g. backup detail of the same backup), because the HIG avoids duplicate messages in view. Mechanism: GUI reports `WindowActive(bool, page)` to the daemon (F14; M1-S09, `dbus-api.md`).
- Hint `desktop-entry` = app ID → Plasma associates name/icon; the app appears under System Settings → Notifications → Applications with "Popups", "In history", "During Do Not Disturb". Additionally `kestic.notifyrc` in `/usr/share/knotifications6/` (U6; model `kupdaemon.notifyrc`). Event filtering without KNotifications was proven ineffective in spike M0-S11: `kestic.notifyrc` appears under *System Services → Kestic*, `desktop-entry` separately under *Applications → Kestic*; event toggles do not suppress `notify-rust` popups → dedicated F3 toggles in Kestic (§9.6) are mandatory.
- Events: `BackupFailed`, `BackupWarning`, `BackupOverdue`, `UnpluggedReminder` (calm transient `Urgency::Normal` reminder for a removable drive past its unplugged threshold, gated by `on_overdue`, mapped to `BackupOverdue` in `kestic.notifyrc`, 1 action `ShowBackup`), `MaintenanceFailed`, `ManualRunBlocked` (FR-29/30), `RestoreFinished` (only when window is in background), `RemovableBackupFinished` (targeted F3 exception for removable drives: calm, transient `Urgency::Normal` notice when backups on a removable drive finish `Ok`, with 0 or 1 action `EjectDestination` «Safely Remove» when mounted in UDisks2, #707); `ResticUpdateAvailable` is added post-MVP with FR-51.
- Content: Title = backup name + short status; text = sentence per §9.4; at most two actions. "Details" opens the run detail for error/warning, or the backup detail for overdue. Second action: "Retry" or action from FR-37. Never "Quit Kestic".
- Urgency (U7): error and `BackupOverdue` `Normal` + persistent; warning, `UnpluggedReminder`, and `RemovableBackupFinished` `Normal` + transient (`Lifetime::Transient`; post-MVP with FR-51 also the restic update notice); never `Critical`, never `Low`.
- No notification on success for non-removable destinations (F3, HIG) or on "Waiting"; removable drives emit `RemovableBackupFinished` so users know when it is safe to unplug.
- **One-time notice on first window close** (U9): system notification "Kestic keeps backing up in the background." without action; permanently stated in Settings and in the handbook.

### 10.3 Progress View in the Notification Area (FR-53, U5)

Plasma offers `org.kde.JobViewServerV2.requestView(desktopEntry, capabilities, hints)`, used in KDE as `KUiServerV2JobTracker` (Dolphin file copies). A run thus appears in the notification area with progress, speed, remaining time, and "Cancel" — the HIG-preferred way for progress and, due to K1, the way to make an active run visible (FR-53, MVP, M3). Driving it from Rust via `zbus` requires keeping a persistent D-Bus `Connection` in the handle.

While restic is searching files (phase `scanning`), Kestic reports `percent` 0, no amounts (`processedBytes` and `totalBytes` 0), and no speed, so that Plasma shows an indeterminate bar; the text matches the heading ("Home folder: backing up · looking through files"). After scanning finishes, Kestic reports percentage, amounts, and speed as usual. When restic reports per-file errors while running (backups or restores), the text appends "1 error" / "n errors" («n Fehler») next to the progress (AC-M9-155-2, AC-M9-155-3).
