# Scheduling, Automation, and Daemon

Acceptance criteria for the D-Bus API, autostart, schedule, overdue, run conditions, backoff, queue, maintenance, locks, pause, monitoring, sleep, catch-up, package update, and Plasma progress view. Test isolation per [test-strategy.md](../test-strategy.md); time zone in clock tests: Europe/Zurich; UPower, NetworkManager, logind, Notifications, and Portal as D-Bus fakes.

## D-Bus API v1 (M1-S09)

- **AC-M1-09-1** (F14) – *Given* a running daemon, *when* a second starts, *then* the second exits (bus name taken) · Test: D-Bus
- **AC-M1-09-2** (F14) – *Given* an invalid backup change over D-Bus (e.g. empty source), *then* the daemon rejects with an error, `config.toml` unchanged · Test: D-Bus
- **AC-M1-09-3** (F14) – *Given* a valid backup change over D-Bus, *when* the call returns, *then* the daemon has written `config.toml`, the GUI has not opened the file · Test: D-Bus
- **AC-M1-09-4** (F14) – *Given* a running backup, *when* its status changes, *then* the daemon emits a status signal on the versioned interface (`…Kestic1`) · Test: D-Bus
- **AC-M1-09-5** (F14) – *Given* M1 completed, *then* `docs/spec/dbus-api.md` describes all methods and signals of v1, including `ManualRunBlocked` · Test: manual (review)
- **AC-M1-09-6** (F14, FR-30) – *Given* a backup whose source disappears between display and click, *when* the GUI invokes manual start, *then* the daemon emits D-Bus signal `ManualRunBlocked` with backup ID and reason (`source_unavailable` or `destination_unreachable`) on `…Kestic1`, no restic process, and the open GUI shows an in-window message · Test: D-Bus + GUI-Smoke
- **AC-M1-09-7** (FR-30) – *Given* the same case without an open window (started from the System Tray), *then* in addition to the signal the daemon sends a desktop notification (notifyrc event `ManualRunBlocked`) with the reason · Test: D-Bus (Notification fake)

## Autostart Mode (M1-S12)

- **AC-M1-12-1** (E11) – *Given* no `config.toml`, *when* `kestic daemon --autostart` starts, *then* exit 0 without System Tray entry and without bus name · Test: D-Bus
- **AC-M1-12-2** (E11) – *Given* no `config.toml`, *when* `kestic daemon` (without `--autostart`) starts, *then* it runs, claims the bus name, and accepts an initial config over D-Bus · Test: D-Bus
- **AC-M1-12-3** (E11) – *Given* valid `config.toml`, *when* `kestic daemon --autostart` starts, *then* it runs and shows the System Tray · Test: D-Bus

## Clock Trait (M1-S18)

- **AC-M1-18-1** (P36) – *Given* simulated clock at 2026-12-01 12:00, *when* `core` assigns a run timestamp, *then* 2026-12-01 12:00; after advancing by 2 hours the next is 14:00 · Test: Unit
- **AC-M1-18-2** (P36) – *Given* source code of `core` and `daemon`, *then* no time-dependent part reads the system clock directly, only via the Clock trait; its production implementation uses the system clock · Test: Unit (lint/review in `just verify`)

## GUI Starts Daemon (M1-S21)

- **AC-M1-21-1** – *Given* no running daemon, *when* the GUI starts, *then* it launches `kestic daemon` (without `--autostart`), bus name claimed within 5 s · Test: D-Bus
- **AC-M1-21-2** – *Given* daemon not startable (e.g. invalid binary path in test), *when* the GUI starts, *then* the status bar permanently shows "The background service is not running. Scheduled backups will not run." («Der Hintergrunddienst läuft nicht. Geplante Backups finden nicht statt.») with action "Start Background Service" («Hintergrunddienst starten») · Test: GUI-Smoke
- **AC-M1-21-3** – *Given* running daemon, *when* the GUI starts, *then* no second daemon, no warning · Test: D-Bus

## Scheduler (M3-S01)

- **AC-M3-01-1** (FR-03, F1) – *Given* "daily 12:00", last success Mon 12:00, *when* simulated clock reaches Tue 12:00, *then* exactly one run due (`pending` → `running`) · Test: Unit (simulated clock)
- **AC-M3-01-2** (FR-03, F1) – *Given* "Mon/Wed/Fri 20:00", *when* clock runs from Mon 20:01 to Fri 20:01, *then* (a) due times exactly Wed 20:00 and Fri 20:00, and (b) none on Tue and Thu · Test: Unit (simulated clock)
- **AC-M3-01-3** (FR-03, F1) – *Given* "every 3 days from 2026-12-01, 09:00", *when* clock runs to 2026-12-10 09:01, *then* slots 01, 04, 07, 10 December 09:00 · Test: Unit (simulated clock)
- **AC-M3-01-4** (F1, missed slots) – *Given* "daily 12:00", last success Sun 12:00, machine off Mon 11:00 to Tue 14:00 (Mon 12:00 and Tue 12:00 missed), *when* daemon starts Tue 14:00, *then* (a) **exactly one** catch-up run (not two), and (b) until it succeeds the backup counts as overdue (two missed schedule slots) · Test: Unit (simulated clock)
- **AC-M3-01-5** (F1, DST gap) – *Given* "daily 02:30", *when* clock runs across Sun 2027-03-28 (02:00 → 03:00), *then* (a) run due at 03:00 (next valid minute), and (b) exactly once · Test: Unit (simulated clock)
- **AC-M3-01-6** (F1, P13, DST fold) – *Given* "daily 02:30", *when* clock runs across Sun 2026-10-25 (02:30 twice), *then* due exactly once on that day · Test: Unit (simulated clock)
- **AC-M3-01-7** (F1, suspend gap) – *Given* "daily 12:00", suspend Mon 10:00 to Mon 15:00, *when* wake-up is simulated, *then* exactly one run due · Test: Unit (simulated clock + logind fake)
- **AC-M3-01-8** (F1, schedule anchor) – *Given* a new or changed schedule, *when* saved, *then* slots count only from this point on: destination without prior `check`, at 16:31 saved "Verify: daily 16:32" → (a) no run at 16:31, (b) first `check` at 16:32; backup "daily 12:00" with last success yesterday 12:00, changed today at 15:00 to "daily 14:00" → (c) no immediate run, (d) next run tomorrow 14:00, (e) overdue count resets at the change; switching from "manual only" to "daily 12:00" at 15:00 → (f) no immediate run, (g) first run tomorrow 12:00; and (h) if only the verify schedule changes, the clean-up schedule still catches up a missed slot · Test: Unit (simulated clock) + D-Bus

## State `pending` and Overdue (M3-S02)

- **AC-M3-02-1** (Glossary §5.1) – *Given* due backup that cannot start, *then* state `pending` (`ausstehend`) with exact one reason from: run condition not met, source unavailable, destination unreachable, queued, backoff after error · Test: Unit (one case per reason)
- **AC-M3-02-2** (Glossary "overdue" / «überfällig») – *Given* "Mon/Wed/Fri 20:00", last success Mon 20:00, *when* Wed 20:00 and Fri 20:00 pass without success, *then* (a) overdue from Fri 20:00, and (b) not yet at Wed 20:01 · Test: Unit (simulated clock)
- **AC-M3-02-3** (Glossary "overdue", configurable count) – *Given* setting "3 missed slots" and "daily 12:00", *then* (a) after two slots not overdue, and (b) overdue after the third · Test: Unit
- **AC-M3-02-4** (Glossary, negative) – *Given* overdue backup, *when* a run ends with `ok` or `warning` (`Warnung`), *then* (a) no longer overdue, and (b) on `error` (`Fehler`) it remains overdue · Test: Unit
- **AC-M3-02-5** ([zustaende.md](../ui/zustaende.md) §6.3) – *Given* a backup waiting simultaneously due to missing source, battery, and backoff, *when* state is displayed, *then* (a) "Waiting: Source unavailable" («Wartet: Quelle nicht verfügbar») appears (precedence: Source > Destination > Run condition (Power > Network > Metered > Allowed network) > Queue > Backoff), (b) the remaining reasons appear in the tooltip, and (c) this applies identically in GUI, System Tray, and History · Test: Unit + GUI-Smoke

## Run Conditions (M3-S03)

- **AC-M3-03-1** (FR-13, default) – *Given* a new backup, *then* (a) "on AC power only" («nur am Strom») is active, and (b) "with network only" («nur mit Netzwerk») is active if the destination is a network destination; for a local folder or drive there are no network conditions · Test: Unit
- **AC-M3-03-2** (FR-13, power) – *Given* due backup and UPower `OnBattery=true`, *then* (a) `pending` (reason run condition), and (b) run starts on `OnBattery=false` without waiting for the next slot · Test: D-Bus (fake)
- **AC-M3-03-3** (FR-13, metered) – *Given* "not on metered connection" («nicht bei getakteter Verbindung») and NetworkManager `Metered=yes`, *then* (a) `pending`, and (b) starts on `Metered=no` · Test: D-Bus (fake)
- **AC-M3-03-4** (FR-13, network X) – *Given* "only on network Heim", active connection "Café", *then* (a) `pending`, and (b) run starts when switching to "Heim" · Test: D-Bus (fake)
- **AC-M3-03-5** (FR-13, no network) – *Given* "with network only", NetworkManager without connection, *then* `pending` · Test: D-Bus (fake)
- **AC-M3-03-6** (FR-13, alert logic) – *Given* run condition unmet across two slots, *then* (a) exactly one "overdue" notification, and (b) none before · Test: D-Bus (Notification fake, simulated clock)
- **AC-M3-03-7** (FR-13b) – *Given* UPower `OnBattery=true` and "on AC power only", *when* started manually, *then* (a) Kestic shows the unmet condition and offers "Start Anyway" («trotzdem starten»), (b) backup runs after confirmation, (c) remains `pending` without confirmation, and (d) the override applies only to this run · Test: D-Bus (fake) + GUI-Smoke

## Destination Unreachable, Backoff, Lock (M3-S04)

- **AC-M3-04-1** (FR-30, F2, P32) – *Given* stopped `rest-server` (connection refused immediately), *when* slot 12:00 is reached, *then* (a) pre-check fails, (b) no restic process is created, (c) state becomes `pending` (reason destination unreachable), and (d) retries occur at 12:05, 12:20, 13:20 and afterwards only at the next regular slot · Test: Integration (rest-server) + simulated clock
- **AC-M3-04-6** (F2, backoff from end of attempt) – *Given* pre-check fails each time only after connect timeout 10 s, *when* slot 12:00:00 is reached, *then* (a) retries occur at 12:05:10, 12:20:20, and 13:20:30 · Test: Unit (simulated clock, check fake with 10 s duration)
- **AC-M3-04-7** (P32) – *Given* REST destination with stopped `rest-server`, real clock, *when* a scheduled run becomes due, *then* (a) state is `pending` (destination unreachable) within 15 s of due time · Test: Integration (timing)
- **AC-M3-04-2** (FR-30) – *Given* `pending` due to destination unreachable, *when* NetworkManager reports a network change and `rest-server` is running again, *then* (a) the run starts immediately · Test: Integration + D-Bus (fake)
- **AC-M3-04-3** (FR-30, alert) – *Given* destination unreachable on scheduled run, *then* (a) no notification until overdue, (b) on **manual** start FR-30 applies ("Back up now" disabled with visible reason), and (c) `ManualRunBlocked` appears only on state change between display and click · Test: Integration + Notification fake
- **AC-M3-04-4** (E13, F2: `backup` exit 11 → `pending` + backoff) – *Given* second process holds **exclusive** lock (running `restic check`), *when* a scheduled backup run starts and `backup` ends with exit 11, *then* (a) `pending` (backoff after error), (b) retries 5/15/60 min from end of last attempt, and (c) no immediate notification · Test: Integration + simulated clock
- **AC-M3-04-8** (E13, F2, F4: `forget` exit 11 → `warning` + "forget pending") – *Given* second running `restic backup --stdin` holds **non-exclusive** lock, *when* a Kestic backup runs, *then* (a) `backup` exit 0, (b) `forget` exit 11, (c) run `warning` (`Warnung`) with "forget pending" («forget offen»), and (d) no backoff for the backup · Test: Integration
- **AC-M3-04-11** (FR-30) – *Given* availability status (refresh when opening window or System Tray menu) and destination with stopped server, *when* NetworkManager reports a network change, *then* (a) the daemon additionally refreshes the pre-check (in total at most once per 60 s), (b) "Back up now" is disabled afterwards with "Destination unreachable", and (c) "Back up now" is active again after the next check when the server is running again · Test: D-Bus (NM fake) + Integration (`rest-server`)
- **AC-M3-04-9** (P33) – *Given* all restic invocations generated by Kestic (`backup`, `forget`, `prune`, `check`), *then* (a) none contains `--retry-lock` · Test: Unit
- **AC-M3-04-5** (F2, permanent error, negative) – *Given* wrong repo password in secret store, *when* the run ends with exit 12, *then* (a) `error` (`Fehler`), (b) immediate notification, and (c) no retry · Test: Integration

## Queue and Maintenance (M3-S05)

- **AC-M3-05-1** (§5.1 Queue) – *Given* backups A and B on the same destination, both due at 12:00, *then* (a) they run sequentially, and (b) B is `pending` (Queued) meanwhile · Test: Integration
- **AC-M3-05-2** (FR-45, F11, P15) – *Given* destination without custom setting, *then* (a) `prune` Sundays 12:00, (b) `check` on the first Sunday of the month 12:00, and (c) in December 2026 `check` on Sun 2026-12-06 12:00 · Test: Unit (simulated clock)
- **AC-M3-05-3** (FR-45) – *Given* running backup on destination Z, *when* the maintenance run for Z becomes due, *then* (a) it starts only after the backup ends, and (b) during a maintenance run no backup starts on Z · Test: Integration
- **AC-M3-05-4** (Maintenance run, F4) – *Given* backup A with pending `forget` (last run `warning` due to exit 11), *when* maintenance run starts, *then* (a) first `forget --tag kestic:<A> --group-by tags`, and (b) then `prune` · Test: Integration
- **AC-M3-05-5** (F11, negative) – *Given* due maintenance run and UPower `OnBattery=true` or NetworkManager `Metered=yes`, *then* (a) `pending`, and (b) starts on AC power and unmetered · Test: D-Bus (fake)
- **AC-M3-05-6** (FR-11) – *Given* due `check`, *then* (a) `restic check` without `--read-data`, and (b) result as maintenance run in the destination's history · Test: Integration
- **AC-M3-05-7** (NFR-08 for `prune`, P10, P41) – *Given* the user enables or changes a destination's `prune` schedule, *then* (a) preview (`prune --dry-run --no-lock`) and confirmation with clear consequence appear beforehand, and (b) scheduled `prune` runs afterwards do not prompt again · Test: GUI-Smoke + Integration
- **AC-M3-05-8** (NFR-08, P41) – *Given* running backup on the same destination (non-exclusive lock), *when* `prune` preview is requested, *then* (a) it returns a result instead of exit 11, and (b) the invocation contains `--no-lock` · Test: Integration (temp repo)
- **AC-M3-05-9** ([ui/hauptbereiche.md](../ui/hauptbereiche.md) §7.8, Maintenance run detail) – *Given* a maintenance run with pending `forget` for backup A (2 snapshots removed), successful `prune` (1.3 MB freed), and `check`, *when* its run detail is opened, *then* (a) title "Maintenance on ‹Date›" («Wartung vom ‹Datum›»), (b) status line "Cleaned up and verified · ‹Duration›" («Aufgeräumt und geprüft · ‹Dauer›»), (c) below it the destination name, and in the "Result" («Ergebnis») tab (d) "A: 2 snapshots removed" («A: 2 Snapshots entfernt»), (e) "Clean up: 1.3 MB freed" («Aufräumen: 1.3 MB freigegeben», only when restic reports the space, [restic-integration.md](../restic-integration.md) §Maintenance), and (f) "Verify: no errors found" («Prüfen: keine Fehler gefunden») · Test: Unit + GUI-Smoke

## Stale Locks (M3-S06)

- **AC-M3-06-1** (FR-19, P16) – *Given* stale lock from own host, created by SIGKILL of a running exclusive `restic check` (or lock-file fixture with own hostname and non-existent PID), *when* the next run starts, *then* (a) `backup` exits with code 11 **[verified, restic 0.19.1: exclusive lock left behind by SIGKILL of `check` blocks `backup` and `forget` with exit 11 until `restic unlock`]**, (b) Kestic detects the stale lock and offers `unlock`, (c) the run proceeds afterwards, and (d) a run cancelled with SIGTERM leaves no lock (restic releases it) and triggers no offer · Test: Integration
- **AC-M3-06-2** (FR-19, P16, negative) – *Given* lock of a running backup (another process active), *then* (a) **no** `unlock` offer · Test: Integration
- **AC-M3-06-3** (FR-19, P16, negative) – *Given* lock with foreign hostname, *then* (a) **no** `unlock` offer, even without a matching local process · Test: Integration (lock file with foreign hostname as fixture directly in repo; `RESTIC_HOST` does not change the hostname in the lock)

## Pausing (M3-S07)

- **AC-M3-07-1** (FR-13a) – *Given* backup A paused, *when* its slot is reached, *then* (a) no run for A, and (b) backup B on the same destination runs normally · Test: Unit (simulated clock)
- **AC-M3-07-2** (FR-13a, P14, global) – *Given* global pause, *then* (a) no scheduled run, (b) no maintenance run, and (c) a manual run (FR-13b) starts anyway · Test: Unit
- **AC-M3-07-3** (FR-13a, P14, "for n hours") – *Given* pause "for 4 hours" («für 4 Stunden») from 10:00, *when* clock reaches 14:00, *then* (a) pause is lifted, and (b) a slot missed during pause is caught up once · Test: Unit (simulated clock)
- **AC-M3-07-4** (FR-13a, P14, overdue) – *Given* pause across three slots, *then* (a) no overdue warning appears during pause, (b) System Tray shows "paused since <time>" («pausiert seit <Zeitpunkt>») with SNI status `Active` (K1 = B, pause in panel), and (c) after pause only subsequent slots count toward "overdue" · Test: Unit + D-Bus (Notification fake)

## Monitoring (M3-S08)

- **AC-M3-08-1** (FR-12, F3) – *Given* default settings, *then* (a) `error` (`Fehler`), `warning` (`Warnung`), and "overdue" («überfällig») each generate a notification, and (b) `ok` generates only an entry in System Tray and History · Test: D-Bus (Notification fake)
- **AC-M3-08-2** (F3, toggleable) – *Given* event kind "Warning" disabled, *when* a run ends with exit 3, *then* (a) no notification, and (b) `warning` still appears in History and System Tray · Test: D-Bus (Notification fake)
- **AC-M3-08-3** (FR-12) – *Given* three backups (`ok`, `pending`, overdue), *then* Overview shows all three with status, reason, and next slot · Test: GUI-Smoke (screenshot)
- **AC-M3-08-4** (NFR-11, NFR-04) – *Given* main window closed, *when* a scheduled run runs, *then* (a) System Tray shows status and progress, and (b) the run appears in History afterwards · Test: D-Bus + manual
- **AC-M3-08-5** (FR-37) – *Given* a backup with permanent error (exit 12), *when* Overview or Detail is shown, *then* (a) "Update Saved Password…" («Gespeichertes Passwort aktualisieren…») replaces the "Back up now" button, and (b) "Back up now anyway" («Trotzdem jetzt sichern») is in the ⋮ menu · Test: GUI-Smoke
- **AC-M3-08-6** (FR-13b) – *Given* three backups, one with missing source and one with exit 12, *when* "Back up all now" («Alle jetzt sichern», Overview or System Tray) is chosen, *then* (a) only the third starts, and (b) a message (also in History) names the two skipped ones with reason · Test: D-Bus + GUI-Smoke

## Sleep (M3-S09)

- **AC-M3-09-1** (F9) – *Given* a run starts, *then* (a) Kestic holds a Portal inhibit (Idle + Suspend), (b) Kestic holds a logind `sleep` inhibitor in `delay` mode, and (c) both are released after the run ends · Test: D-Bus (Portal and logind fake)
- **AC-M3-09-2** (F9, lid closed) – *Given* running backup, *when* logind sends `PrepareForSleep(true)`, *then* (a) SIGTERM to restic, (b) run `interrupted` (`unterbrochen`), and (c) `delay` inhibitor released · Test: D-Bus (fake) + Integration
- **AC-M3-09-3** (F9) – *Given* `interrupted` run, *when* `PrepareForSleep(false)` follows, *then* (a) `pending`, and (b) starts as soon as run conditions are met · Test: D-Bus (fake)
- **AC-M3-09-4** (F9, manual) – Close lid during a real run; after wake-up the backup continues or restarts; PowerDevil prevents automatic sleep on inactivity during a run · Test: manual (→ manual-acceptance.md)

## Catch-Up (M3-S10)

- **AC-M3-10-1** (§5.2, NFR-11) – *Given* overdue backup, *when* the daemon starts and run conditions are met, *then* (a) exactly one catch-up run, and (b) "overdue" notification · Test: Unit + D-Bus (Notification fake)
- **AC-M3-10-2** (§5.2, negative) – *Given* overdue backup, run condition unmet at daemon startup, *then* (a) `pending` (run condition), and (b) no run · Test: Unit + D-Bus (fake)
- **AC-M3-10-3** (§5.1) – *Given* run with status `running` in History, *when* the daemon starts, *then* it sets it to `interrupted` before scheduling new runs · Test: Unit

## Package Update (M3-S11)

- **AC-M3-11-1** (E11) – *Given* daemon running from binary in temp directory, *when* the file is replaced via `rename` and no run is active, *then* (a) it restarts itself with the new binary · Test: Integration (temp directory)
- **AC-M3-11-2** (E11) – *Given* running backup, *when* the binary is replaced, *then* (a) the backup finishes, and (b) restart occurs afterwards · Test: Integration
- **AC-M3-11-3** (E11, negative) – *Given* another file in the same directory replaced, *then* (a) no restart · Test: Integration
- **AC-M3-11-4** (E11, build revision) – *Given* the daemon starts (after a package update the restarted process writes the same line), *then* its startup line in the journal names (a) package version, (b) Git hash of the built state, (c) `-dirty` if versioned source files were modified at build time, (d) `unknown` instead of the hash if built without `git` or outside an own checkout, and (e) PID · Test: Integration

## Progress View in Plasma (M3-S12)

- **AC-M3-12-1** (FR-53) – *Given* starting backup run, *when* the daemon registers it, *then* (a) the `JobViewServerV2` fake receives `requestView` with Kestic's desktop ID, (b) afterwards receives progress (percent), and (c) at the end receives completion with status · Test: D-Bus (fake)
- **AC-M3-12-2** (FR-53, FR-21) – *Given* running run with progress view in Plasma, *when* cancelled there, *then* (a) the run ends with `cancelled` (`abgebrochen`) · Test: D-Bus (fake) + manual

## Scheduled Source Check (M3-S13)

- **AC-M3-13-1** (FR-29, P36) – *Given* source type "Drive" («Laufwerk»), volume unmounted, *when* slot 12:00 is reached, *then* (a) no restic process, (b) `pending` (Source unavailable), and (c) no notification · Test: Unit (simulated clock, mountinfo fake)
- **AC-M3-13-2** (FR-29) – *Given* this state, *when* UDisks2 reports mounting with matching UUID, *then* the run starts without waiting for the next slot · Test: D-Bus (UDisks2 fake)
- **AC-M3-13-3** (FR-29, negative) – *Given* the same state, *when* a different volume (different UUID) is mounted, *then* it remains `pending` · Test: D-Bus (UDisks2 fake)
- **AC-M3-13-4** (FR-29, Glossary "overdue" / «überfällig») – *Given* "daily 12:00", source unavailable across two slots, *then* (a) with the second missed slot exactly one "overdue" notification, and (b) none before · Test: Unit (simulated clock) + D-Bus (Notification fake)
- **AC-M3-13-5** (FR-29) – *Given* source type "Folder" («Ordner»), source path missing, *when* slot is reached, *then* (a) `pending` (Source unavailable), and (b) each subsequent slot checks again · Test: Unit (simulated clock)

## GUI Editors for Schedule, Run Conditions, Pause, and Maintenance (M3-S14)

- **AC-M3-14-1** (FR-03, P35) – *Given* new backup, *when* the Schedule editor opens, *then* (a) "daily 12:00" is preselected, and (b) selectable "daily at", "on weekdays at", "every n days from date" · Test: GUI-Smoke (screenshot)
- **AC-M3-14-2** (FR-03, negative) – *Given* "on weekdays" without weekday or "every 0 days", *then* (a) saving is disabled, and (b) field is marked · Test: GUI-Smoke + Unit
- **AC-M3-14-3** (FR-13) – *Given* Run Conditions editor of a new backup on a network destination (for local destination: only "on AC power only" and a notice), *then* (a) "on AC power only" and "with network only" are active, and (b) selectable "not on metered connection" and "only on network …" (selection from known connections) · Test: GUI-Smoke (offscreen + screenshot)
- **AC-M3-14-4** (FR-13a) – *Given* Pause menu, *then* (a) "1 hour", "3 hours", "until tomorrow", "until I resume", and (b) each per backup and global · Test: GUI-Smoke (offscreen + screenshot)
- **AC-M3-14-5** (FR-45, FR-11, P15) – *Given* Maintenance editor of a new destination, *then* (a) "Clean up: Sundays 12:00" («Aufräumen: sonntags 12:00») and "Verify: first Sunday of the month 12:00" («Prüfen: erster Sonntag im Monat 12:00»), and (b) changes to the clean-up schedule trigger confirmation per AC-M3-05-7 · Test: GUI-Smoke (offscreen + screenshot)
- **AC-M3-14-6** (NFR-09) – *Given* each of the four editors, *when* using keyboard only, *then* (a) all fields are reachable, and (b) every control has an accessible name · Test: GUI-Smoke (focus order, accessible names) + manual
- **AC-M3-14-7** (F14) – *Given* change in an editor, *when* saved, *then* (a) sent via D-Bus to the daemon, (b) daemon updates config and schedule, and (c) next slot in Overview matches · Test: D-Bus (dbus-run-session)
- **AC-M3-14-8** (U18) – *Given* changed schedule or run conditions, *when* `[Save]` (`[Speichern]`), *then* (a) `UpdateBackup` over D-Bus, (b) `core` validates, (c) only then in `config.toml`, and (d) unchanged before with draft only in GUI · Test: D-Bus (dbus-run-session)
- **AC-M3-14-9** (U18) – *Given* unsaved changes in Schedule or Run Conditions editor, *when* left, *then* (a) prompt "Save changes?" («Änderungen speichern?») with `[Save]` (`[Speichern]`) and `[Discard]` (`[Verwerfen]`), and (b) "Discard" leaves `config.toml` unchanged · Test: GUI-Smoke

## Hourly Schedules (`EveryNHours`, M7-#211)

- **AC-M7-211-1** (FR-03, `EveryNHours`, DST) – *Given* `Schedule::EveryNHours { interval_hours }` (`1..=23`, default `1`), *then* (a) `Schedule::validate()` rejects `0` and `>= 24` and accepts `1..=23`, (b) `backup_slots_between` and `next_backup_slots` generate slots at exact intervals of `interval_hours` hours, and (c) across DST spring gap (`Europe/Zurich` 2027-03-28) and DST autumn fold (`Europe/Zurich` 2026-10-25) no slot is skipped or duplicated · Test: Unit (simulated clock)
- **AC-M7-211-2** (F1, catch-up & overdue) – *Given* `EveryNHours`, *then* (a) missing multiple hourly slots triggers at most **one** catch-up run (most recent missed slot, no cascade), (b) the overdue threshold scales with `interval_hours` (e.g. `interval_hours = 4`, threshold `2`: after 1 missed slot not yet overdue, after 2 overdue), and (c) a schedule change sets the anchor to `now` · Test: Unit (simulated clock)
- **AC-M7-211-3** (UI, summary, i18n, V-01..V-08) – *Given* `BackupScheduleEditPage`, *then* (a) the frequency selector offers "Every n hours" («Alle n Stunden», `every_n_hours`) with hour SpinBox (`1..=23`, default `1`), hides weekdays, start date, and time, and disables saving with field highlight on `0`, (b) summary shows «Stündlich» / "Every hour" for `1` and «Alle N Stunden» / "Every N hours" for `2..=23`, and (c) GUI-Smoke, `check-qml-tokens.sh`, and i18n lints pass · Test: Unit + GUI-Smoke (DE/EN)
- **AC-M7-211-4** (Spec, docs & PO) – `docs/spec/requirements.md` (`FR-03`), `docs/spec/domain-model.md`, `docs/spec/ui/hauptbereiche.md`, `docs/spec/verhalten/zeitsteuerung.md`, `site/src/content/docs/guides/schedule-and-retention.md`, and `po/de/kestic.po` are updated · Test: Static / `just verify`

## USB Plug-In Backup (M9-#706)

- **AC-M9-706-1** (FR-22, removable identity & `#736` item 3) – *Given* a local destination on a mounted UDisks2 removable drive, *when* added, connected, or updated, *then* (a) the daemon persists `is_removable`, `fs_uuid`, `drive_label`, and `mount_relative_path` in `config.toml` without bumping `config_version` (and clears them if edited to a non-removable path), and (b) `gui/src/backend/restore.rs` prefers D-Bus `is_removable` and tightens the legacy path fallback so bare `/media`, `/run/media`, and `/run/media/<user>` are rejected (`>= 3` components under `/media`, `>= 5` under `/run/media/<user>`) · Test: Unit + D-Bus (UDisks2 fake)
- **AC-M9-706-2** (FR-22, `Schedule::OnConnect`) – *Given* `Schedule::OnConnect { min_interval_hours }` (`1..=720`, default `24`) and `Backup::unplugged_reminder_days` (`1..=365`, default `None`), *then* (a) invalid bounds are rejected and valid values round-trip in TOML/JSON, (b) `OnConnect` is rejected on non-removable destinations (including on reassign), while adopting an `OnConnect` backup onto a non-removable destination validates the schedule bounds first and downgrades it to `Schedule::ManualOnly`, and (c) `OnConnect` produces zero calendar slots · Test: Unit + Integration
- **AC-M9-706-3** (FR-22, calm offline drives & reminders) – *Given* a disconnected removable destination without UUID mismatch, *then* (a) `is_overdue` is `false`, `has_problem` is `false`, `destinations_have_attention` is `false`, and no `BackupOverdue` notification is sent, (b) `destination_state.last_connected_at_unix` and `last_unplugged_reminded_at_unix` persist across restarts (migration v11), and (c) after 14 days (or `unplugged_reminder_days`) a transient reminder notification fires at most once per 7 days via `Clock` · Test: Unit (simulated clock) + D-Bus (Notification fake)
- **AC-M9-706-4** (FR-22, transitions, cooldown, shifted mountpoint, UUID mismatch) – *Given* a removable destination with an `OnConnect` backup, *when* UDisks2 reports a `disconnected → connected` transition, *then* (a) it arms and runs once `min_interval_hours` since `last_success_at` has elapsed, UDisks2 signal bursts never double-trigger, and a shifted mountpoint (e.g. `/Drive` → `/Drive1`) is followed via `fs_uuid` + `mount_relative_path`, and (b) active cooldown, pause, permanent error, or a mismatched `fs_uuid` do not run (UUID mismatch sets `has_problem = true` and notifies clearly) · Test: D-Bus (UDisks2 fake)
- **AC-M9-706-5** (FR-22, preconditions, cancel, restart) – *Given* an armed `OnConnect` backup, *then* (a) unmet preconditions (AC power, source unavailable, destination busy) keep it `Pending` while connected and clear `Pending` on unmount, (b) cancelling disarms the current mount session until unmount → remount, and (c) daemon restart preserves `last_connected_at_unix` and cooldown from SQLite and does not spuriously arm an already-mounted drive · Test: D-Bus (UDisks2 + UPower fakes)
- **AC-M9-706-6** (Spec & single additive DTO field) – *Given* the approved Trimmed Option A design, *then* `DestinationSummaryDto` adds only `last_connected_at_unix: Option<i64>` (deriving `unplugged_days`, `unplugged_reminder_due`, and cooldown in pure `core` helpers), and `docs/spec/architecture.md`, `docs/spec/domain-model.md`, `docs/spec/dbus-api.md`, and `docs/spec/verhalten/zeitsteuerung.md` document the behaviour · Test: Static / `just verify`

## USB Safe-Removal Protection, Completion Notice & Eject (M9-#707)

- **AC-M9-707-1** (FR-22, safe-removal handle & progress) – *Given* an active run (`Backup`, `Maintenance`, `Meta`, or `Restore`) on a removable local destination, *then* (a) Plasma `JobView` (for `Backup`, `Maintenance`, `Restore`) and System Tray stay active and the daemon holds a read-only open directory handle (`std::fs::File::open`) on the resolved destination path, and (b) the handle is dropped strictly before releasing the last destination claim and before emitting `StatusChanged` or `RemovableBackupFinished` (including on cancel, error, or interruption) · Test: D-Bus + Integration
- **AC-M9-707-2** (FR-22, completion notice, F3 exception & batching) – *Given* a backup on a removable destination finishing `Ok`, *when* no further backup, recheck, pending `MetaWork`, or due maintenance remains on that destination, *then* (a) the daemon sends a transient (`Urgency::Normal`, non-resident) `RemovableBackupFinished` notification naming the drive, (b) non-removable destinations send no notification on `Ok` (F3 preserved), (c) `Warning`, `Error`, `Cancelled`, and `Interrupted` do not emit `RemovableBackupFinished`, and (d) multi-backup batches notify once after the final run completes · Test: D-Bus (Notification fake)
- **AC-M9-707-3** (FR-22, UDisks2 eject & notification action) – *Given* a removable destination, *then* (a) `RemovableBackupFinished` offers «Safely Remove» when UDisks2 reports the drive mounted and `ActionInvoked` triggers eject (sending a calm failure notice on error), (b) D-Bus `EjectDestination` refuses non-removable (`InvalidInput`) and busy (`AlreadyRunning`) destinations, unmounts via UDisks2 `Filesystem.Unmount({})` (never forced), locks any `CryptoBackingDevice` via `Encrypted.Lock({})`, and calls `Drive.PowerOff({})` / `Drive.Eject({})` only when no sibling partition remains mounted or unlocked (`EjectOutcome::UnmountedOtherVolumesMounted` otherwise), (c) maps `DeviceBusy` to `net.daester.Kestic.Error.DriveBusy`, and (d) releases its claim before refreshing availability, clearing `removable_connected` / `armed_on_connect`, and emitting `StatusChanged` · Test: D-Bus (UDisks2 + Notification fakes)
- **AC-M9-707-4** (Spec & i18n) – `docs/spec/dbus-api.md`, `docs/spec/verhalten/oberflaeche.md`, `docs/spec/verhalten/zeitsteuerung.md`, `docs/spec/ui/tray-und-benachrichtigungen.md`, `packaging/kestic.notifyrc`, `po/kestic.pot`, and `po/de/kestic.po` are updated and pass all i18n lints · Test: Unit + i18n tests

## USB Plug-in Schedule UI, Calm Unplugged Status & Eject Affordance (M9-#708)

- **AC-M9-708-1** (FR-22, schedule edit UI) – *Given* `BackupScheduleEditPage` opened for a backup, *when* the target destination is removable, *then* (a) `scheduleFrequencyCombo` offers 6 options including `"When drive is connected"` (`on_connect`) with `scheduleMinIntervalHoursSpinBox` (disabling `Save` and showing `scheduleMinIntervalHoursInvalidBorder` when invalid, e.g. `0`), (b) `unpluggedReminderCheck` and `unpluggedReminderDaysSpinBox` (bounded by `core` `formState`) are visible and save `unplugged_reminder_days`, and (c) non-removable destinations offer only 5 options and hide `unpluggedReminderCheck` · Test: GUI-Smoke (`daemon/tests/it/destination_forms_gui_smoke/restic_and_maintenance.rs`)
- **AC-M9-708-2** (FR-22, calm unplugged status) – *Given* a removable destination that is disconnected (without UUID mismatch), *when* shown on `OverviewPage` and `DestinationDetailPage`, *then* (a) it renders icon `drive-removable-media` with calm `text` color (`statusColorKind == "text"`, never negative/`overdue`), (b) it displays `"Drive not plugged in"` («Laufwerk nicht eingesteckt»), and (c) the `Safely Remove` button is hidden while unplugged · Test: GUI-Smoke (`daemon/tests/it/destination_forms_gui_smoke/restic_and_maintenance.rs`)
- **AC-M9-708-3** (FR-22, eject affordance) – *Given* a connected removable destination, *when* shown across Overview, `BackupDetailPage`, and `DestinationDetailPage`, *then* (a) `overviewSafelyRemoveButton` (when `!isRunning && lastRunOk`), `backupDetailSafelyRemoveAction` (when `!isRunning`), and `destSafelyRemoveAction` are visible and enabled (when not busy and daemon usable), (b) triggering `Safely Remove` invokes `EjectDestination` (UDisks2 `Unmount` + `PowerOff`/`Eject`), and (c) the destination switches immediately to the calm unplugged state · Test: GUI-Smoke (`daemon/tests/it/destination_forms_gui_smoke/restic_and_maintenance.rs`, EN & DE, wide & narrow)
