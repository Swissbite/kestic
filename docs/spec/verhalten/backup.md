# Backup, Configuration, and History

Acceptance criteria for the domain model, configuration, sources, exclude rules, retention, backup execution, run history, logs, command transparency, and shell environment. Test isolation per [test-strategy.md](../test-strategy.md); `<state>` = `$XDG_STATE_HOME/kestic`.

## Domain Model (M1-S01)

- **AC-M1-01-1** (F15) – *Given* a new backup and a new destination, *when* created, *then* each receives an 8-character Base32 ID (`[a-z2-7]{8}`); two consecutively generated IDs differ · Test: Unit
- **AC-M1-01-2** (F15) – *Given* an existing backup, *when* renamed or its source is changed, *then* the ID remains the same · Test: Unit
- **AC-M1-01-3** (Glossary, P38) – *Given* the model, *when* a run is created, *then* it has exactly one kind from `RunKind::Backup`, `RunKind::Maintenance`, `RunKind::Restore`, `RunKind::Meta`; a backup run belongs to exactly one backup; a restore run belongs to exactly one destination, with a backup reference only if the snapshot is assigned to a backup (foreign and orphaned snapshots: none); maintenance and metadata runs belong to exactly one destination; status is one of `pending` (`ausstehend`), `running` (`läuft`), `ok`, `warning` (`Warnung`), `error` (`Fehler`), `cancelled` (`abgebrochen`), `interrupted` (`unterbrochen`) · Test: Unit

## Config TOML (M1-S02)

- **AC-M1-02-1** (F13, NFR-03) – *Given* a destination and a backup, *when* the config is saved and loaded, *then* all fields are identical (round-trip); file `$XDG_CONFIG_HOME/kestic/config.toml` with `config_version` · Test: Unit
- **AC-M1-02-2** (NFR-03, FR-08) – *Given* a destination with a repo password and REST credentials, *when* saved, *then* `config.toml` contains no secret value, only secret references · Test: Unit
- **AC-M1-02-3** (F13) – *Given* `config.toml` with an unknown, higher `config_version`, *when* loaded, *then* Kestic rejects it with an error message and does not overwrite it · Test: Unit

## Run Backup (M1-S07)

- **AC-M1-07-1** (FR-28) – *Given* backup `<backup-id>` with a source, *when* it runs, *then* the snapshot carries the exact tag `kestic:<backup-id>` · Test: Integration
- **AC-M1-07-2** (FR-28) – *Given* a first snapshot, *when* a second run starts with a different `RESTIC_HOST`, *then* restic finds the parent (`--group-by tags`), output without "no parent snapshot found" · Test: Integration
- **AC-M1-07-3** (F13) – *Given* an exclude rule in the text field, *when* the backup runs, *then* `$XDG_STATE_HOME/kestic/excludes/<backup-id>.txt` exists with these rules, is passed via `--exclude-file`, and excluded paths are absent from the snapshot · Test: Integration
- **AC-M1-07-4** (FR-28) – *Given* two backups to the same destination, each run once, *then* the snapshot query per backup returns only snapshots with its own tag · Test: Integration

## Run History and Logs (M1-S08)

- **AC-M1-08-1** (FR-18) – *Given* a completed run, *when* the daemon restarts, *then* history shows the run with time, duration, status, exit code; data under `$XDG_STATE_HOME/kestic/` · Test: Integration
- **AC-M1-08-2** (FR-18, NFR-02) – *Given* a run with repo and REST passwords, *then* no secret value appears in the log or history · Test: Integration
- **AC-M1-08-3** (FR-34) – *Given* a run, *when* saved, *then* history contains every executed restic command with timestamp, duration, exit code · Test: Integration
- **AC-M1-08-4** (F13) – *Given* a backup with 120 runs, 30 of them older than 90 days (simulated clock), *when* log retention runs, *then* exactly the logs older than 90 days **and** not among the last 100 runs are deleted (here 20); the remaining 100 are kept · Test: Unit
- **AC-M1-08-5** (FR-18) – *Given* a completed run, *when* its detail view opens, *then* it shows title, status line, and the "Result" («Ergebnis») tab per [hauptbereiche.md](../ui/hauptbereiche.md) §7.8 (Backup, Maintenance, Restore, and Metadata) · Test: GUI-Smoke

## Cancel Run and Interrupted Runs (M1-S10)

- **AC-M1-10-1** (FR-21) – *Given* a running backup, *when* "Cancel" («Abbrechen») is triggered, *then* restic receives SIGTERM, exits, run is `cancelled` (`abgebrochen`) · Test: Integration
- **AC-M1-10-2** (FR-21) – *Given* a run with status `running` (`läuft`) in history (daemon killed hard), *when* the daemon restarts, *then* it sets it to `interrupted` (`unterbrochen`) · Test: Integration
- **AC-M1-10-3** (FR-21) – *Given* a running backup, *when* terminated via "Cancel" (SIGTERM), *then* `restic list locks --no-lock` returns no lock (restic releases it on cleanup) · Test: Integration
- **AC-M1-10-4** (FR-21, FR-19) – *Given* a stale exclusive lock (SIGKILL of a running `restic check` or a lock-file fixture with the test system's hostname and a non-running PID), *when* a backup run starts on the same destination, *then* restic exits with code 11 (exclusive lock from `check` blocks `backup` and `forget` until `restic unlock`), and Kestic shows the error per the error table with action `unlock` · Test: Integration

## Command Transparency (M1-S14)

- **AC-M1-14-1** (FR-34, F17) – *Given* a run, *when* "Copy Command" («Befehl kopieren») is triggered, *then* the clipboard contains the restic invocation with binary path, all arguments, `nice`/`ionice`, exclude-file path, and `RESTIC_PASSWORD_COMMAND='kestic secret get <dest-id>'` · Test: Unit
- **AC-M1-14-2** (FR-34, NFR-02) – *Given* a REST destination, *when* the command is generated, *then* it contains `RESTIC_REST_PASSWORD="$(kestic secret get <dest-id> rest)"`, no plaintext secret value · Test: Unit
- **AC-M1-14-3** (FR-34) – *Given* the copied command against a temp repo, *when* run in a shell (with test secret service), *then* same exit code as the run in Kestic · Test: Integration
- **AC-M1-14-4** (K2) – *Given* expert mode off, *when* a run is viewed, *then* "Show Command" («Befehl anzeigen») is present in the ⋮ menu and works the same as with expert mode on · Test: GUI-Smoke

## Edit and Remove Destination and Backup (M1-S19)

- **AC-M1-19-1** (FR-56, U18) – *Given* a backup, *when* source or exclude rules are changed and saved via `[Save]` (`[Speichern]`), or the name is confirmed in the "Rename" («Umbenennen») dialog (one field), *then* the GUI calls `UpdateBackup`, the daemon writes `config.toml`, backup ID stays the same · Test: D-Bus + GUI-Smoke
- **AC-M1-19-2** (FR-56, P39) – *Given* a backup with two snapshots, *when* "Remove from Kestic…" («Aus Kestic entfernen…») is triggered, *then* confirmation dialog with consequence "The snapshots remain in the destination" («Die Snapshots bleiben im Ziel erhalten», without dry-run); after confirmation the backup is absent from `config.toml`, `restic snapshots --tag kestic:<backup-id>` still returns 2 snapshots · Test: Integration + GUI-Smoke
- **AC-M1-19-3** (FR-56, P39) – *Given* a destination without backups, *when* "Remove Destination" («Ziel entfernen») is confirmed, *then* it is absent from `config.toml`, its secrets are removed from the Secret Service, repository unchanged (`restic snapshots` still exits 0) · Test: Integration
- **AC-M1-19-4** (FR-56, P39) – *Given* a destination with assigned backups, *when* "Remove Destination" is triggered, *then* Kestic refuses with a notice naming those backups (remove them first or assign them to another destination) · Test: D-Bus
- **AC-M1-19-5** (FR-56) – *Given* confirmation dialog "Remove from Kestic…" or "Remove Destination", *when* cancelled, *then* `config.toml` and Secret Service unchanged · Test: D-Bus
- **AC-M1-19-6** (FR-56, U18) – *Given* a REST destination, *when* address or credentials are changed and saved, *then* connection test runs first (pre-check P32, password check, repo ID match P42); only on success `UpdateDestination` and save, otherwise old connection unchanged and error shown · Test: Integration
- **AC-M1-19-7** (U18) – *Given* backup or destination editor with unsaved changes, *when* left, *then* prompt "Save changes?" («Änderungen speichern?») with `[Save]` (`[Speichern]`) and `[Discard]` (`[Verwerfen]`); until saved, `config.toml` is unchanged · Test: GUI-Smoke + D-Bus

## Assign Backup to Another Destination (M1-S22)

- **AC-M1-22-1** (FR-56) – *Given* a backup with two snapshots in destination A and destination B, *when* assigned to destination B and saved, *then* the next run in B finds no parent and creates the first snapshot of the `kestic:<backup-id>` series there; in A, `restic snapshots --tag kestic:<backup-id>` still returns 2 · Test: Integration
- **AC-M1-22-2** (FR-56, P39) – *Given* A had only this backup, *when* it is assigned to B, *then* A can be removed via "Remove Destination" · Test: D-Bus
- **AC-M1-22-3** (FR-56, FR-49) – *Given* A contains metadata snapshots `kestic-meta:<backup-id>`, *when* the backup is assigned to B, *then* they remain unchanged in A (`restic snapshots --tag kestic-meta:<backup-id>` same count), and a Kestic instance connected to A offers the backup for take over per FR-49 · Test: Integration
- **AC-M1-22-4** (FR-56) – *Given* backup `b1` was reassigned from destination A to B and A is still configured, *when* `b1`'s snapshot list opens, *then* it shows the snapshots on B and a section "Earlier snapshots on ‹A›" («Frühere Snapshots auf ‹A›») with the old snapshots (including restore from them); after removing A, the section disappears · Test: Integration + GUI-Smoke
- **AC-M1-22-5** (FR-56) – *Given* a backup's "Destination" («Ziel») page, *when* it opens, *then* it lists the current and remaining destinations without preselection ([nebenseiten.md](../ui/nebenseiten.md) §8.8), and "Switch Destination…" («Ziel wechseln…») is active only after choosing another destination · Test: GUI-Smoke

## Exclude Rules Model and Exclude File (M2-S01)

- **AC-M2-01-1** (FR-02, F13) – *Given* a backup with exclude rules, *when* a run starts, *then* the exclude file is at `<state>/excludes/<backup-id>.txt`, and the restic invocation contains `--exclude-file` with that exact path · Test: Unit
- **AC-M2-01-2** (FR-02; globs, negation, and env expansion behave as in [restic-integration.md](../restic-integration.md), likewise AC-M2-01-3 to -05) – *Given* a source with `a/.git/x`, `proj/b/.git/y`, `a/f.txt` and rule `.git`, *when* backed up, *then* the snapshot contains `a/f.txt` and no `.git` path at any level · Test: Integration (temp repo)
- **AC-M2-01-3** (FR-02) – *Given* rule `**/build/**`, *when* backed up, *then* all files under any `build` folder are absent, `build.txt` remains · Test: Integration (temp repo)
- **AC-M2-01-4** (FR-02) – *Given* expert rule `$TESTROOT/src/excl` and `TESTROOT` set, *when* backed up, *then* `src/excl` is absent (env variable expanded in the exclude file) · Test: Integration (temp repo)
- **AC-M2-01-5** (FR-02) – *Given* rules `dir/*` and `!dir/inner`, *when* backed up, *then* `dir/inner/` is in the snapshot, `dir/other.txt` is not · Test: Integration (temp repo)
- **AC-M2-01-6** (FR-02, negative) – *Given* expert rule `.*\.txt$`, *when* backed up, *then* all `.txt` files are in the snapshot (not regex), and Kestic does not silently translate the rule into a glob · Test: Integration (temp repo)
- **AC-M2-01-7** (FR-02, P8) – *Given* `HOME=/home/alt` and a simple folder rule for `/home/alt/Downloads`, *when* the exclude file is generated, *then* it contains `$HOME/Downloads` · Test: Unit
- **AC-M2-01-9** (FR-02, P8) – *Given* a simple folder rule for `/media/daten/tmp` (outside `$HOME`), *then* the exclude file contains `/media/daten/tmp` as an absolute, anchored path · Test: Unit
- **AC-M2-01-10** (FR-02, P8) – *Given* an exclude file with `$HOME/Downloads`, generated under `HOME=/home/alt`, *when* used with `HOME=/home/neu` and source `/home/neu`, *then* `/home/neu/Downloads` is absent from the snapshot · Test: Integration (temp repo, `HOME` set to tempdir per run)
- **AC-M2-01-8** (FR-02, negative) – *Given* an expert rule with comma or space in the path, *when* the exclude file is generated, *then* it appears unchanged on its own line and excludes that exact path · Test: Integration (temp repo)

## Exclude Rules GUI (M2-S02)

- **AC-M2-02-1** (FR-02, F12) – *Given* expert mode off, *when* the editor opens, *then* folder rules are editable and "Add Folder…" («Ordner hinzufügen») uses the folder chooser (#549) · Test: GUI-Smoke (offscreen + screenshot)
- **AC-M2-02-2** (F12) – *Given* 2 folder rules and 3 expert rules, expert mode off, *when* the editor opens, *then* 2 folder rules are editable and "Additional rules (3)" («weitere Regeln (3)») is read-only with a link into expert mode · Test: GUI-Smoke
- **AC-M2-02-3** (E16) – *Given* expert mode on, *when* the editor opens, *then* all rules are editable as text in full restic syntax; same "Expert mode" («Expertenmodus») toggle as for command transparency (FR-34) · Test: GUI-Smoke (offscreen + screenshot)
- **AC-M2-02-4** (NFR-09) – *Given* the editor in both modes, *when* using keyboard only (Tab, Enter, Space, Esc), *then* adding, editing, removing, and saving rules is possible; every control has an accessible name · Test: GUI-Smoke + manual
- **AC-M2-02-5** (FR-02, F14) – *Given* a changed rule, *when* saved, *then* the daemon writes `config.toml` and regenerates the exclude file; the GUI writes no file · Test: D-Bus (dbus-run-session)
- **AC-M2-02-6** (U18) – *Given* changed exclude rules, *when* `[Save]` (`[Speichern]`) is clicked, *then* the GUI calls `UpdateBackup` via D-Bus; until then the draft lives only in the GUI, `config.toml` unchanged; if `core` rejects, the GUI shows the error and keeps the draft · Test: D-Bus (dbus-run-session)
- **AC-M2-02-7** (U18) – *Given* unsaved changes, *when* the editor is left, *then* prompt "Save changes?" («Änderungen speichern?») with `[Save]` (`[Speichern]`) and `[Discard]` (`[Verwerfen]`); without changes, no prompt · Test: GUI-Smoke

## Ineffective Negation Notice (M2-S03)

- **AC-M2-03-1** (FR-02) – *Given* rules `dir` and `!dir/inner`, *when* the editor checks, *then* notice on `!dir/inner` that negation has no effect under a wholly excluded folder, with suggestion `dir/*` · Test: Unit + GUI-Smoke
- **AC-M2-03-2** (FR-02, negative) – *Given* `dir/*` and `!dir/inner`, *then* no notice · Test: Unit
- **AC-M2-03-3** (FR-02) – *Given* notice shown, *when* saved anyway, *then* it is saved (notice, not a block) · Test: Unit

## Exclude Rules Linter (FR-27, #709)

- **AC-M8-709-1** (FR-27) – *Given* an expert rule starting with `HOME/` or `!HOME/` without `$`, *when* linted, *then* a non-blocking `MissingEnvPrefix` warning is emitted with `$HOME/…` or `!$HOME/…` as suggestion; bare `HOME`, `${HOME}/…`, `/HOME/…`, and unset variables do not warn · Test: Unit + GUI-Smoke
- **AC-M8-709-2** (FR-27) – *Given* a duplicate or redundant rule across excluded folders, the Trash preset, or earlier expert lines without an intervening override (`!` / re-exclusion), *when* linted, *then* a non-blocking `DuplicateRule` warning is emitted; re-exclusions or re-negations after an intervening override do not warn · Test: Unit + GUI-Smoke
- **AC-M8-709-3** (FR-27) – *Given* a lint warning in **Backup → Exclude Rules**, *when* its quick-fix action is triggered, *then* `IneffectiveNegation` replaces the parent rule with `dir/*`, `MissingEnvPrefix` prepends `$` on that line, `DuplicateRule` removes the redundant line, and stale line numbers leave the text unchanged · Test: Unit + GUI-Smoke
- **AC-M8-709-4** (FR-27) – *Given* expert exclude lines, *when* classified by `classify_exclude_line`, *then* blank/comment, `!` negation, plain path (including escaped `\*`), and unescaped glob pattern lines are distinguished · Test: Unit

## Preview / Dry-Run (M2-S04)

- **AC-M2-04-1** (FR-17) – *Given* a source with known files and exclude rules, *when* "Preview" («Vorschau») runs, *then* list and total size match `restic backup --dry-run -vv` (same arguments); no snapshot is created · Test: Integration (temp repo)
- **AC-M2-04-2** (FR-17) – *Given* a backup without a snapshot in the destination, *when* preview runs, *then* size estimate for the first backup · Test: Integration (temp repo)
- **AC-M2-04-3** (FR-17, P32, negative) – *Given* a REST destination with stopped `rest-server`, *when* "Preview" is clicked, *then* pre-check fails (connect timeout 10 s), no restic process, "Destination unreachable" («Ziel nicht erreichbar») per FR-37 within 15 s of click · Test: Integration (stopped `rest-server`, timing)

## Retention Model and Validation (M2-S05)

- **AC-M2-05-1** (FR-05) – *Given* one rule each of `--keep-last`, `--keep-hourly`, `--keep-daily`, `--keep-weekly`, `--keep-monthly`, `--keep-yearly` with a number and "unlimited" («unbegrenzt»), *when* `forget` is built, *then* option with `n` or `unlimited` respectively · Test: Unit
- **AC-M2-05-2** (FR-05) – *Given* one rule each of `--keep-within`, `--keep-within-hourly/-daily/-weekly/-monthly/-yearly` with `30d`, `6m`, `2y`, *then* duration unchanged in invocation; invalid duration `30x` rejected · Test: Unit
- **AC-M2-05-3** (FR-05) – *Given* preset "Standard", *then* `--keep-daily 7 --keep-weekly 4 --keep-monthly 12` · Test: Unit
- **AC-M2-05-4** (FR-05, negative) – *Given* no rule, *when* saved, *then* `core` rejects with message, config unchanged · Test: Unit
- **AC-M2-05-5** (FR-05, negative) – *Given* any valid retention, *then* `forget` never contains `--unsafe-allow-remove-all` · Test: Unit
- **AC-M2-05-6** (FR-05) – *Given* backup `<backup-id>`, *then* `forget` contains `--tag kestic:<backup-id> --group-by tags` and never touches a snapshot with `kestic-meta:<backup-id>` or of another backup · Test: Integration (temp repo with two backups + metadata snapshot)
- **AC-M2-05-7** (FR-05) – *Given* one snapshot each (via `--time`, 12:00) on 2026-11-01, 02, 03, 04 and 2026-11-12, 13, 14, 15 (gap 5–11 November), *when* `forget --dry-run` runs with `--keep-daily 7` or `--keep-within-daily 7d`, *then* `--keep-daily 7` keeps the 7 most recent days with snapshots (15, 14, 13, 12, 4, 3, 2; removes 1) and `--keep-within-daily 7d` keeps only days within 7 days before the latest (15, 14, 13, 12; removes 1–4) · Test: Integration (temp repo)
- **AC-M2-05-8** (FR-05) – *Given* latest snapshot 60 days old and `--keep-within 30d`, *when* `forget` runs, *then* the latest remains (period measured from the latest snapshot, not from now) · Test: Integration (temp repo)

## Retention GUI and Preview (M2-S06)

- **AC-M2-06-1** (FR-05) – *Given* the Retention editor, *when* opened, *then* "by count" («nach Anzahl») and "by time period" («nach Zeitraum») can be combined plus presets; for `daily` (`täglich`), text explains "the last n daily snapshots" vs. "daily snapshots of the last n days" · Test: GUI-Smoke
- **AC-M2-06-2** (FR-05, NFR-08, P41) – *Given* changed retention and a destination with snapshots, *when* "Preview" («Vorschau») is run, *then* per snapshot "keep" («behalten») with reason (from "Reasons" of `forget --dry-run --no-lock`) or "remove" («entfernen»); nothing is deleted in the repo · Test: Integration (temp repo) + GUI-Smoke
- **AC-M2-06-3** (NFR-08, P10) – *Given* preview would remove 5 snapshots, *when* saved, *then* confirmation "5 snapshots will be removed on the next run, cannot be undone" («5 Snapshots werden beim nächsten Lauf entfernt, nicht rückgängig»); without confirmation, old retention remains · Test: GUI-Smoke
- **AC-M2-06-5** (NFR-08, P10, negative) – *Given* preview removes no snapshot, *when* saved, *then* no confirmation; a later `forget` after a backup with the same retention does not prompt again · Test: GUI-Smoke + Integration
- **AC-M2-06-4** (NFR-09) – *Given* the Retention editor, *when* using keyboard only, *then* fields, presets, preview, and confirmation are reachable · Test: GUI-Smoke + manual
- **AC-M2-06-6** (NFR-08, P41) – *Given* a running backup on the same destination (non-exclusive lock, e.g. `restic backup --stdin` with slow source), *when* "Preview" is run, *then* result instead of exit 11; invocation contains `--no-lock` · Test: Integration (temp repo)
- **AC-M2-06-7** (U18) – *Given* changed retention rules, *when* `[Save]` (`[Speichern]`), *then* `UpdateBackup` via D-Bus, `core` validates, only then does the change appear in `config.toml`; unchanged before · Test: D-Bus (dbus-run-session)
- **AC-M2-06-8** (U18) – *Given* unsaved changes, *when* the editor is left, *then* prompt "Save changes?" («Änderungen speichern?») with `[Save]` (`[Speichern]`) and `[Discard]` (`[Verwerfen]`); "Discard" leaves `config.toml` unchanged · Test: GUI-Smoke
- **AC-M19-873-1** (#873, NFR-08) – *Given* changed retention rules of a backup that has snapshots, *when* the preview (a) cannot start or (b) fails, *then* nothing is saved and the dialog names the reason · Test: GUI-Smoke
- **AC-M19-873-2** (#873) – *Given* that dialog, *then* (a) **Cancel** has the focus, (b) cancelling keeps the old rules and the entered values, (c) **Save Anyway** saves exactly once · Test: GUI-Smoke
- **AC-M19-873-3** (#873) – *Given* the dialog opened from "Save changes?" while leaving the page, *when* cancelled, *then* the page stays open with its unsaved values · Test: GUI-Smoke
- **AC-M19-873-4** (#873) – *Given* a failed preview, *when* Kestic (a) knows that the backup has no snapshots, *then* it saves without the dialog; *when* it (b) does not know, *then* the dialog appears · Test: Unit + GUI-Smoke
- **AC-M19-873-5** (#873) – *Given* that dialog at (a) the default and (b) the minimum width, *then* it shows exactly one error message, all buttons are at the bottom and none is cut off · Test: GUI-Smoke

## `forget` After Backup, Partial Success (M2-S07)

- **AC-M2-07-1** (FR-05, F4) – *Given* backup ends with exit 0, *then* `forget --tag kestic:<backup-id> --group-by tags` follows with the rules, run `ok` · Test: Integration (temp repo)
- **AC-M2-07-2** (F4) – *Given* backup ends with exit 3, *then* `forget` runs anyway, run `warning` (`Warnung`) · Test: Integration (temp repo, unreadable file via `chmod 000`; not as root, otherwise skipped)
- **AC-M2-07-3** (F4, P11) – *Given* a second running `restic backup --stdin` (slow source) holds a **non-exclusive** lock, *when* the Kestic backup runs, *then* `backup` exits 0, subsequent `forget` exits 11, run `warning` (`Warnung`), backup marked in state as "forget pending" («forget offen») · Test: Integration (temp repo, foreign backup as lock holder)
- **AC-M2-07-4** (F4) – *Given* a backup with "forget pending", *when* the next backup or maintenance run on the destination runs, *then* `forget` is executed and the marker is cleared · Test: Integration (temp repo)
- **AC-M2-07-5** (F4, negative) – *Given* backup ends with exit 1, *then* no `forget`, run `error` (`Fehler`) · Test: Integration (temp repo)

## Exit 3: Unread Files (M2-S08)

- **AC-M2-08-1** (F4) – *Given* a file without read permission (`chmod 000`) in the source, *when* the backup ends with exit 3, *then* the run detail lists that exact path under "unread files" («nicht gelesene Dateien») · Test: Integration (temp repo; not as root, otherwise skipped)
- **AC-M2-08-2** (F4) – *Given* the list from AC-M2-08-1, *when* "Add to exclude rules" («zu Ausschluss-Regeln hinzufügen») is clicked, *then* the backup contains a rule for the path and the next run ends without this warning · Test: Integration + GUI-Smoke

## Source Check and Drive (M2-S09)

- **AC-M2-09-1** (FR-29) – like AC-M1-23-1, additionally for drive sources: *Given* a "Drive" («Laufwerk») source unmounted, with a different FS UUID, or empty, *when* the backup is shown in GUI or System Tray, *then* "Back up now" («Jetzt sichern») is disabled, reason ("Drive not mounted" / «Laufwerk nicht eingehängt», "Different drive" / «anderes Laufwerk», "Source empty" / «Quelle leer») next to it and in tooltip; no restic process · Test: GUI-Smoke + D-Bus (mount fake)
- **AC-M2-09-2** (FR-29, FR-30) – like AC-M1-09-6/-7, additionally for drive sources: *Given* drive mounted when shown, unmounted before click, *when* "Back up now" is clicked, *then* `ManualRunBlocked` with reason `source_unavailable`, no restic process · Test: D-Bus (mount fake)
- **AC-M2-09-3** (F10) – *Given* source on a different filesystem from `/` or `$HOME` per `/proc/self/mountinfo` (including subfolders thereof) with a block device, *when* the backup is created, *then* source type "Drive" and FS UUID of the device are saved (via `blkid` or udev, not from mountinfo) · Test: Unit (simulated mountinfo + device fake)
- **AC-M2-09-7** (F10) – *Given* source on a filesystem without UUID (sshfs, NFS, tmpfs per mountinfo), *when* created, *then* source type "Drive", identifier = mount source + filesystem type (e.g. `nas:/fotos` + `nfs4`) · Test: Unit (simulated mountinfo)
- **AC-M2-09-4** (F10, FR-29) – *Given* source type "Drive" and manual run, *when* beforehand (a) unmounted, (b) different UUID or different mount source/type, or (c) mountpoint empty, *then* in every case no restic process, message "Source unavailable" («Quelle nicht verfügbar») naming the respective case · Test: Unit (simulated mountinfo + device fake + temp dir, three cases)
- **AC-M2-09-5** (FR-29, negative) – *Given* an empty, unmounted mountpoint as source (without check restic would create a 0 B snapshot with exit 0), *then* Kestic does not invoke `backup` · Test: Integration (temp repo, empty folder as "Drive")
- **AC-M2-09-6** (F10) – *Given* source type "Folder" on the same filesystem as `$HOME`, empty, *then* the backup runs normally (empty check only for "Drive") · Test: Integration

## Nested Sources (M2-S10)

- **AC-M2-10-1** (FR-31) – *Given* backup `~` to destination Z, *when* backup `~/Bilder` to Z is created, *then* warning "`~/Bilder` is already included in backup `~`" («`~/Bilder` ist bereits in Backup `~` enthalten»); saving remains possible · Test: Unit + GUI-Smoke
- **AC-M2-10-2** (FR-31, negative) – *Given* the same sources on different destinations, *then* no warning · Test: Unit
- **AC-M2-10-3** (FR-31, negative) – *Given* `/data/foto` and `/data/fotos`, *then* no warning (comparison by path components, not string prefix) · Test: Unit

## Effective Configuration Overview (M2-S11)

- **AC-M2-11-1** (FR-04) – *Given* a fully configured backup, *when* the overview opens, *then* it shows source, source type, destination, all exclude rules (incl. expert rules), retention in plain text, options, and exclude-file path · Test: GUI-Smoke (screenshot)
- **AC-M2-11-2** (FR-04, NFR-02) – *Given* the overview, *then* no secret values, only notices such as "Password in KWallet" («Passwort in KWallet») · Test: GUI-Smoke
- **AC-M2-11-3** (manual) – Comprehensibility of exclude and retention editors verified by a person without restic knowledge · Test: manual (→ `manual-acceptance.md`)

## Format Log View (M6-S12)

- **AC-M6-12-1** (FR-18, NFR-10, NFR-02) – *Given* a run with restic JSON lines (`verbose_status`, `status`, `summary`, `error`/`exit_error`, `forget`), *when* the log view in run detail is opened, *then* (a) it shows understandable, translated text lines instead of raw JSON blocks, (b) unknown message types fall back tolerantly to a readable fallback, and (c) secrets remain redacted · Test: Unit + GUI-Smoke
- **AC-M6-12-2** (FR-18) – *Given* filter `[All ▾]` (`[Alle ▾]`: All · Warnings · Errors) and search field in the log view, *when* filtered by severity or search term, *then* (a) Kestic filters by the structured log level and displayed text, and (b) not by substring search in raw JSON · Test: Unit + GUI-Smoke
- **AC-M6-12-3** (FR-18) – *Given* "Copy Log" («Log kopieren») or active expert mode, *when* the user copies the log or inspects raw data, *then* (a) the copied log is directly readable and free of secrets, and (b) the raw log remains accessible via "Open Log File" («Log-Datei öffnen», or optionally in expert mode) · Test: Unit + GUI-Smoke
- **AC-M6-12-4** (FR-18, #66) – *Given* a maintenance run with `prune --json` (restic ≥ 0.20.0), *when* run detail shows "Result" («Ergebnis»), *then* (a) there is a table with rows repacked, removed, deleted, total freed, remaining, and unused after `prune` and columns blobs and size, (b) `forget` shows the removed snapshots and `check` shows the error count, and (c) for restic 0.18 and 0.19 (no `prune --json`) Kestic shows the text as before, without a table and without parsing further text lines · Test: Unit (JSON fixture) + Integration (0.18.0 and latest version)
- **AC-M6-12-5** (FR-18, #66) – *Given* a run with progress lines, warnings, and errors, *when* the "Log" («Protokoll») tab is open, *then* (a) each message is one line with time, severity, and text, (b) progress lines (`[0:01] 100.00% …`) are condensed to one line per phase, (c) warnings and errors are highlighted (by icon or text in addition to colour), and (d) the last line at the bottom is fully visible and not half cut off · Test: GUI-Smoke + Unit
- **AC-M6-12-6** (NFR-09, UX-Review #107, A-29) – *Given* a log line with severity warning or error, *when* its `Accessible.name` is read, *then* (a) it starts with the severity as a word («Warnung: …» / "Warning: …", «Fehler: …» / "Error: …") · Test: GUI-Smoke

## Retention and Snapshots with Multiple Kestic Tags (#152) (M6-S17)

- **AC-M6-17-1** (#152, FR-05, AC-M4-07-6) – *Given* two backups `b1`, `b2` and two snapshots manually tagged with `kestic:b1` and `kestic:b2`, the older one under rule `--keep-last 1`, *when* `b1`'s retention runs, *then* (a) both snapshots are kept, and (b) neither appears on the list of snapshots to remove · Test: Integration (0.18.0 and latest version)
- **AC-M6-17-2** (#152) – *Given* a backup's retention, *when* it runs, *then* (a) Kestic first calls `forget --dry-run --json` with the rules and `--tag kestic:<id> --group-by tags`, (b) removes from the removal list every snapshot with more than one `kestic:` tag, (c) calls `restic forget <id…>` exactly once with the remaining snapshot IDs, and (d) does not call `forget` if the list is empty · Test: Integration (invocation log)
- **AC-M6-17-3** (#152, FR-05) – *Given* the retention preview, *when* it shows snapshots, *then* (a) snapshots with multiple Kestic tags appear as "keep" («behalten»), and (b) the list of IDs to remove is the same in preview and actual run (same function) · Test: Integration
- **AC-M6-17-4** (#152, FR-34) – *Given* "Show Command" and history, *when* retention has run, *then* (a) they show both invocations (`forget --dry-run --json …` and `forget <id…>`) with timestamp and exit code, and (b) the displayed command contains no secrets · Test: Integration + D-Bus

## Opt-in Retention for Unassigned Snapshots on Destination (#547)

- **AC-M8-547-1** (#547) – *Given* `Destination.untagged_retention`, *when* `config.toml` is loaded or validated, *then* (a) it is disabled by default (`enabled = false`, `tag_filter = None`, default policy) and existing v4 configs load without migration, (b) `core` rejects empty/whitespace tags as well as tags with prefix `kestic:` or `kestic-meta:`, and (c) `DestinationInput` preserves an existing `untagged_retention` across destination edits · Test: Unit (`core`)
- **AC-M8-547-2** (#547) – *Given* an enabled `untagged_retention`, *when* the `forget` plan is built and evaluated, *then* (a) the plan uses `--group-by host,paths` (never `--group-by tags`, never `--unsafe-allow-remove-all`) and optionally `--tag <custom>`, and (b) the `core` filter strictly excludes any snapshot with a `kestic:*` or `kestic-meta:*` tag · Test: Unit (`core`)
- **AC-M8-547-3** (#547) – *Given* destination maintenance with enabled `untagged_retention`, *when* `RunDestinationMaintenance` runs, *then* (a) it executes cleanup of unassigned snapshots before `prune` (and skips it when disabled), (b) splits `forget <id…>` into chunks of 1000 when > 1000 IDs, and (c) leaves `kestic:*` and `kestic-meta:*` snapshots untouched · Test: Integration (`daemon`)

## "Retention" Page Without Scrolling, Remember Window Size (#218) (M6-S28)

- **AC-M6-28-1** (FR-05, #218) – *Given* the default window size, *when* the "Retention" («Aufbewahrung») page in backup detail is open, *then* (a) all rules of both kinds (Last/All, Hourly, Daily, Weekly, Monthly, Yearly) are visible without scrolling, in German and English, (b) they are in a table with units as rows and column groups "By count" («Nach Anzahl»: count, "all" / «alle») and "By time period" («Nach Zeitraum»: amount, unit), and (c) the page has no active scrollbar (content height ≤ page height) · Test: GUI-Smoke (screenshot de/en)
- **AC-M6-28-2** (#218) – *Given* narrow mode (below the 35 gridUnit breakpoint), *when* the page is open, *then* (a) the column groups stack vertically, and (b) no label is truncated · Test: GUI-Smoke
- **AC-M6-28-3** (NFR-09, #218) – *Given* the page, *when* the focus chain is traversed via Tab, *then* (a) it follows the visual order (row by row, left to right) · Test: GUI-Smoke
- **AC-M6-28-4** (#218) – *Given* a window size, *when* Kestic is closed and restarted, *then* (a) the size is stored under `~/.local/state/kestic/`, (b) Kestic restores it on startup, (c) Kestic sets position only where the platform allows it (not under Wayland), and (d) without a saved or with an unusable value (smaller than minimum size), the default size applies · Test: GUI-Smoke + Unit
- **AC-M6-28-5** (#218) – *Given* the other edit pages (Schedule, Run Conditions, Exclude Rules), *when* open at default size, *then* (a) the screenshot of each page shows all fields without scrolling, except Exclude Rules (growing list) · Test: GUI-Smoke

## Retention as a Timeline (#185) (M6-S29)

- **AC-M6-29-1** (FR-05, #185) – *Given* the rules in the form and the backup's configured schedule over two years (for `ManualOnly`, one backup per day as fallback), *when* a rule is changed, *then* (a) `core` computes without a repository which snapshots stay and which rule keeps each, and (b) the timeline updates on every change in the form · Test: Unit + GUI-Smoke
- **AC-M6-29-2** (FR-05, #185) – *Given* a temp repo with backdated snapshots (`restic backup --time`) and the same rules, *when* simulation and `forget --dry-run --json` run, *then* (a) the sets of kept and removed snapshots match, and (b) the rules keeping each snapshot match restic's reasons (count-based and period-based rules) · Test: Integration (0.18.0 and latest version)
- **AC-M6-29-3** (FR-05, #185) – *Given* a destination with snapshots, *when* the "Retention" page shows preview, *then* (a) the same visualisation shows what stays and what is removed (dashed), with per-snapshot reasons from `forget --dry-run --json`, and (b) this happens before "Save" · Test: Integration + GUI-Smoke
- **AC-M6-29-4** (FR-05, NFR-09, #185) – *Given* the timeline, *when* displayed, *then* (a) it is compressed (the last week wide, the year before narrow) with "now" («jetzt») on the right, (b) each rule has its own labelled track in which the unit is distinguishable by Plasma theme colour and tick height and the kind by the band (period filled, count outline only), never colour alone, (c) a band shows how far back the rule reaches, (d) a top track shows all snapshots, and (e) hover or focus shows date and reasons; one snapshot can count for multiple rules, the latest for all · Test: GUI-Smoke (light and dark screenshot) + Unit (marker positions)
- **AC-M6-29-5** (NFR-09, #185) – *Given* the timeline, *when* a screen reader reads the page, *then* (a) below the chart there is a sentence with the simulated frequency and counts per rule («Mit einem Backup pro Tag bleiben 20 Snapshots: 7 tägliche, 2 wöchentliche …» / "With one backup per day, 20 snapshots remain: 7 daily, 2 weekly …"), (b) "Show as list…" («Als Liste anzeigen…») is available, and (c) the chart itself is decorative for screen readers (`Accessible.ignored`) · Test: GUI-Smoke
- **AC-M6-29-6** (FR-05, NFR-09, #594) – *Given* a backup with an hourly schedule (`EveryNHours`, e.g. every 2 hours with `keep_within_hourly: 24h`) or a coarser schedule (`Weekly`, `EveryNDays`, `SpecificWeekdays`), *when* the "Retention" page shows the example timeline, *then* (a) `core` simulates the timestamps of the respective schedule over two years (every 2 hours keeps 12 hourly snapshots under strict `>`) and stays responsive for hourly execution with `Unlimited`, (b) the markers in the chart reflect these snapshots, and (c) the sentence below the chart states the simulated frequency idiomatically in DE and EN · Test: Unit + GUI-Smoke

## Source Contains a Repository (#107, B4) (M6-S46)

- **AC-M6-46-1** (FR-02, #107, B4) – *Given* a backup with source `$HOME` and a local destination under `$HOME/Backups/repo`, *when* backed up, *then* (a) the generated exclude file contains this destination's repository, (b) the snapshot contains no file of the repository, and (c) "Show Command" shows the rule · Test: Integration
- **AC-M6-46-2** (FR-02, #107, B4) – *Given* this backup's exclude-rules editor, *when* shown, *then* (a) the rule appears read-only as "Repository of this destination (automatic)" («Repository dieses Ziels (automatisch)»), (b) it cannot be removed, and (c) it is not in the user's saved list of rules · Test: GUI-Smoke + Unit
- **AC-M6-46-3** (#107, B4) – *Given* the source contains the repository of another local Kestic destination, *when* the source is chosen, the backup is saved, or the backup page is shown, *then* (a) a warning appears with the destination and `[Exclude]` (`[Ausschliessen]`), and (b) `[Exclude]` adds the rule with one click · Test: GUI-Smoke + Unit
- **AC-M6-46-4** (#107, B4) – *Given* paths with symbolic links or `..`, *when* checking whether the source contains a repository, *then* (a) Kestic compares the resolved paths with the same boundaries as the restore check, and (b) it does not check network destinations · Test: Unit (table with temp folders and links)

## Options for restic Experts (#107, B13 (i) and (ii)) (M6-S47)

- **AC-M6-47-1** (#107, B13 (i)) – *Given* a backup's source, *when* "Only this file system" («Nur dieses Dateisystem») is set, *then* (a) the invocation contains `--one-file-system`, (b) "Show Command" shows the option, (c) the option is set for a backup from the onboarding wizard (AC-M6-01-2 (e)), and (d) it stays off for existing backups (no migration enables it) · Test: Unit (invocation) + Integration + GUI-Smoke
- **AC-M6-47-2** (#107, B13 (i)) – *Given* mountpoints beneath the source (fixture of `/proc/self/mountinfo`), *when* preview (dry-run) is shown, *then* (a) it lists these mountpoints, and (b) states per point whether it will be backed up (depending on "Only this file system") · Test: Unit (fixture) + GUI-Smoke
- **AC-M6-47-3** (#107, B13 (ii)) – *Given* "Test path" («Pfad testen») in exclude rules, *when* the result appears, *then* (a) it names the options it does not check (marker files, `--exclude-caches`, size rule), if set for the backup · Test: GUI-Smoke + Unit
- **AC-M6-47c-1** (#355) – *Given* a dry-run result with a mountpoint beneath the source, *when* the state is derived, *then* (a) entries beneath it (or the empty mountpoint itself) → "Will be backed up" («Wird gesichert»), (b) different filesystem with "Only this file system" (even if also excluded) → "Not backed up (only this file system)" («Wird nicht gesichert (nur dieses Dateisystem)»), (c) no entries when the option is off or excluded via marker file (`CACHEDIR.TAG` / `--exclude-if-present`) → "Not backed up (excluded)" («Wird nicht gesichert (ausgeschlossen)») · Test: Unit
- **AC-M6-47c-2** (#355) – *Given* a real temp repo and a source with an excluded subfolder, *when* the dry-run runs, *then* (a) a path beneath the excluded folder is absent from `files` and the mountpoint counts as excluded, (b) an empty, non-excluded mountpoint counts as backed up, and (c) mountpoints with `CACHEDIR.TAG` or `--exclude-if-present` count as excluded, with `--one-file-system` taking precedence over exclusion · Test: Integration (restic 0.18.0 and latest)
- **AC-M6-47c-3** (#355) – *Given* the preview with a mountpoint beneath an excluded folder (fixed `mountinfo`), *when* displayed, *then* (a) the row shows "Not backed up (excluded)" («Wird nicht gesichert (ausgeschlossen)») · Test: GUI-Smoke (screenshot)

## "This Filesystem Only" as Default for New Backups (#353) (M6-S47b)

- **AC-M6-47b-1** (#353) – *Given* a new backup from onboarding or "New Backup", *when* saved, *then* (a) `one_file_system` is set (unless turned off in the wizard), and (b) its backup invocation contains `--one-file-system` · Test: Integration
- **AC-M6-47b-2** (#353) – *Given* a config saved before this change without the field, *when* loaded, *then* (a) the option remains off · Test: Unit
- **AC-M6-47b-3** (#353) – *Given* a source with a mountpoint beneath it, *when* the wizard summary appears, *then* (a) it lists this mountpoint as not backed up, and (b) without a mountpoint beneath it, there is no such line · Test: GUI-Smoke (fixed mountinfo)
- **AC-M6-47b-4** (#353) – *Given* a backup with the option enabled, *when* the user disables it under "Templates" («Vorlagen») and saves, *then* (a) the next invocation has no `--one-file-system` · Test: Integration

## "Show Command" for Every Action (#107, B16) (M6-S49)

- **AC-M6-49-1** (FR-34, #107, B16) – *Given* every action that invokes restic, including `forget` after backup and in retention preview, `prune` and `check` and maintenance preview, `restore` and its preview, a destination's ⋮ menu, and the wizard summaries, *when* the user chooses "Show Command" («Befehl anzeigen»), *then* (a) the action is available there, and (b) it shows the invocation as Kestic starts it · Test: GUI-Smoke + D-Bus
- **AC-M6-49-2** (FR-34, #107, B16) – *Given* the kinds of restic invocations in `core`, *when* compared against the places offering "Show Command", *then* (a) every kind has at least one place · Test: Unit
- **AC-M6-49-3** (FR-34, NFR-02, #107, B16) – *Given* a displayed command, *when* searched for secrets, *then* (a) it contains no password and no credentials, and (b) each backend variable appears either as `NAME="$(kestic secret get <dest-id> <name>)"`, with a value that does not count as a secret, or as a placeholder from an older config (AC-M6-60-3) · Test: Integration

## Results Name Snapshots (#107, B17) (M6-S50)

- **AC-M6-50-1** (FR-18, #107, B17) – *Given* a run with backup and retention, *when* run detail is shown, *then* (a) it names the created snapshot (short ID), (b) it names the snapshots that `forget` removed, and (c) it shows the start time per command · Test: Integration + GUI-Smoke
- **AC-M6-50-2** (FR-07, #107, B17) – *Given* the snapshot browse page, *when* it opens, *then* (a) it shows the header from §8.12 (date, size, host; in expert mode additionally snapshot ID and tags), and (b) duration appears between size and host if restic records it in the snapshot · Test: Unit + GUI-Smoke
- **AC-M6-50-3** (FR-06, #107, B17) – *Given* a snapshot's menu, *when* "Copy Snapshot ID" («Snapshot-ID kopieren») is chosen, *then* (a) the full ID is in the clipboard · Test: GUI-Smoke
- **AC-M6-50-4** (FR-49, #107, B17) – *Given* a group of orphaned snapshots, *when* its heading is shown, *then* (a) it reads «Tag kestic:…» instead of «ID …» · Test: GUI-Smoke

## Shell Environment (#380) (M6-S60)

- **AC-M6-60-1** (FR-34, NFR-02) – *Given* a REST destination with login and an S3 destination, both with saved credentials, *when* the displayed command of `init` and of `snapshots` runs unchanged in `bash`, *then* (a) `init` creates the repository, (b) `snapshots` lists the snapshots, and (c) neither command contains a password or credentials · Test: Integration (restic 0.18.0 and latest)
- **AC-M6-60-2** (FR-34, NFR-02) – *Given* a destination, *when* "Copy Shell Environment" («Shell-Umgebung kopieren») is chosen in the ⋮ menu of destination detail, *then* (a) the clipboard contains after the comment line from (d) an `unset` line for exported variables with the prefixes Kestic clears before starting restic for any destination kind or for flows that modify keys in the repo (including `RESTIC_FROM_`), and for the variables Kestic always removes (`RESTIC_PASSWORD`, `RESTIC_PASSWORD_FILE`, `RESTIC_REPOSITORY_FILE`, `RESTIC_TLS_CLIENT_CERT`, `RESTIC_CACERT`, plus `RESTIC_KEY_HINT`), without removing same-named shell functions, followed by one `export` line each for `RESTIC_REPOSITORY`, `RESTIC_PASSWORD_COMMAND`, and each backend variable, in the same form as in the displayed command, so that after the lines of destination A and then destination B no variable of A with a prefix or name Kestic clears remains set regardless of the kinds of A and B (freely named variables of a generic destination outside these prefixes remain set; that is what (d) states), (b) `restic snapshots` in a shell with these lines lists the snapshots of a REST and an S3 destination, (c) the text contains no password and no credentials, and (d) the first line is a translated comment stating the text is intended for a separate, new terminal session · Test: Integration (restic 0.18.0 and latest) + GUI-Smoke
- **AC-M6-60-3** (NFR-02) – *Given* a destination's backend variables, *when* command or shell environment shows them, *then* (a) each variable with a value in the password store appears as `NAME="$(kestic secret get <dest-id> <name>)"`, (b) a value from config appears in plaintext (region, username, variables without "Secret"), and (c) a value from config appears as `<value>` if the variable name contains `KEY`, `SECRET`, `TOKEN`, `PASS`, `SAS`, or `CREDENTIAL` (older config with "Secret" unchecked); a password in the repository address of an older config appears as `<password>` · Test: Unit
- **AC-M6-60-4** (NFR-02) – *Given* `kestic secret get`, *when* it runs (a) with `--help`, *then* invocation, names, and exit codes appear on stdout, exit 0; *when* (b) an unknown `<name>` follows, *then* stdout stays empty, stderr names the name and invocation, exit 2; *when* (c) nothing is stored under a known `<name>`, *then* stdout stays empty, exit 1 · Test: Integration + Unit

## Multi-Folder Picker for Exclude Rules (#549)

- **AC-M8-549-1** (FR-02, #549) – *Given* a backup's source, *when* "Add Folder…" («Ordner hinzufügen») is opened in exclude rules or in the backup wizard, *then* (a) the dialog opens directly in the source (`sourcePath`, fallback nearest existing parent folder or `$HOME`) without allowing navigation above the source, (b) each folder change reads exactly one level asynchronously (`read_dir`) off the UI thread without files or symlinks and without recursive traversal, and (c) an unreadable folder shows a calm message without crashing · Test: Unit (`file_chooser::tests`) + GUI-Smoke
- **AC-M8-549-2** (FR-02, #549) – *Given* visited folders in the open picker dialog, *when* navigating via breadcrumb, Back button, or filter/hidden toggle, *then* (a) an in-memory session cache serves already visited folders without another disk access and is cleared on close, and (b) a monotonic generation counter discards stale responses · Test: Unit (`file_chooser::tests`)
- **AC-M8-549-3** (FR-02, #549) – *Given* already excluded folders or parent exclude rules (including parent selections staged in the same dialog), *when* subfolders are displayed, *then* (a) those entries are disabled with notice "Already excluded" («Bereits ausgeschlossen») or "Parent excluded" («Übergeordneter Ordner ausgeschlossen»), and (b) staging a parent folder removes already staged subfolders and applying normalises and deduplicates the chosen folders with `$HOME` against existing rules · Test: Unit (`file_chooser::tests`) + GUI-Smoke
- **AC-M8-549-4** (FR-02, NFR-09, #549) – *Given* the picker dialog as a movable modal window resizable in width and height in "Backup → Exclude rules" or in the backup wizard, *when* multiple folders across different subfolders are selected, hidden folders are toggled via `Ctrl+H`, the window is enlarged, and it is operated via keyboard (`Tab`, `Space`, `Enter`, `Backspace`/`Alt+Up`, `Esc`), *then* (a) selections persist across folder changes and the selection list grows proportionally with the window, (b) `[Exclude X folders]` (`[X Ordner ausschliessen]`) applies all selected folders at once, and (c) focus returns to the trigger button on close · Test: GUI-Smoke (wide/narrow/enlarged, DE/EN)

## Import Plain Folder Paths from Expert Rules (#550)

- **AC-M8-550-1** (FR-02, #550) – *Given* a backup's `ExcludeRules` with expert lines, *when* `plan_exclude_folder_import` analyses them, *then* (a) only anchored plain paths (`/…`, `$HOME`, `$HOME/…`) without `..` components, without other `$VAR` references, and not appearing after an earlier `!` negation are marked importable, (b) glob patterns (`*`/`?`/`[`, including `[$]`), `!` negations, relative patterns, regular files existing on disk, and plain paths after an earlier `!` negation stay in the "kept in Expert Rules" list with their reason, and (c) non-existent anchored paths remain importable with `exists_on_disk: false` while already-excluded paths are flagged `already_in_folders: true` · Test: Unit (`core`)
- **AC-M8-550-2** (FR-02, #550) – *Given* selected importable expert lines, *when* `apply_exclude_folder_import` runs, *then* (a) escaped characters (`\\`, `\*`, `\?`, `\[`, `\]`, `\!`, `\#`) are unescaped, `$HOME`-normalized, and deduplicated into `folders` via `merge_exclude_folders`, (b) only the selected lines are removed from `lines` (leaving comments, blank lines, and unselected/complex rules intact), and (c) `to_exclude_file_contents_with_home` produces semantically equivalent restic exclude entries without reordering across `!` negations · Test: Unit (`core`)
- **AC-M8-550-3** (FR-02, NFR-09, #550) – *Given* **Backup → Exclude Rules**, *when* at least one importable folder path exists in Expert Rules (with Expert Mode either on or off), *then* (a) "Import Folders from Expert Rules…" («Ordner aus Expertenregeln übernehmen…») is visible and opens a preview dialog listing checkable importable folders (with a calm "Not found on disk" notice for missing paths) and read-only remaining Expert Rules, (b) confirming updates only the editor draft (`folders` and `lines`) without writing `config.toml` until `[Save]`, and (c) all controls are keyboard-accessible, return focus to the trigger button on close, and pass layout invariants in DE/EN wide and narrow · Test: GUI-Smoke (wide/narrow, DE/EN)

## Detect and Clean Up Non-Existent Excluded Folders (#551)

- **AC-M8-551-1** (FR-02, #551) – *Given* a backup's `source_path` (or `Backup` with `MountInspector`) and `ExcludeRules`, *when* `scan_missing_exclude_folders` / `scan_missing_exclude_folders_for_backup` analyses `folders` and `lines`, *then* (a) when the source is unreachable or missing on disk (including an unmounted `Source::Drive` mountpoint or mismatched drive identity), `source_reachable` is `false` and no entries are marked missing, (b) when the source is reachable as a directory, anchored entries in `folders` (`/…`, `$HOME/…`) and anchored literal paths in `lines` (`/…`, `$HOME/…`, with escaped chars unescaped) whose `metadata` fails with `NotFound` (matching case-insensitively when `ignore_case` / `--iexclude-file` is enabled) are reported as missing while non-`NotFound` errors (e.g. `PermissionDenied`) are not marked missing, and (c) glob patterns (`*`/`?`/`[`), `!` negations, `#` comments, `$VAR` other than `$HOME`, `..`, and unanchored relative patterns (with or without `/`) remain untouched · Test: Unit (`core`)
- **AC-M8-551-2** (FR-02, #551) – *Given* selected missing `folders` indices and `lines` line numbers, *when* `apply_missing_exclude_cleanup` runs, *then* (a) only the selected entries are removed from `folders` and `lines`, leaving existing folders, unselected missing entries, comments, blank lines, and complex rules intact, and (b) remaining rules keep their order · Test: Unit (`core`)
- **AC-M8-551-3** (FR-02, NFR-09, #551) – *Given* **Backup → Exclude Rules**, *when* missing folder entries exist in Excluded Folders and/or Expert Rules while the source folder is reachable on disk, *then* (a) affected entries in Excluded Folders show the "Folder no longer exists" («Ordner existiert nicht mehr») notice and "Clean Up Missing Folders…" («Nicht mehr vorhandene bereinigen…») is visible, (b) clicking it opens a preview dialog listing all affected entries from both areas with checkboxes (checked by default, deselectable), and confirming removes only the selected entries from the editor draft without writing `config.toml` until `[Save]`, (c) when the source folder is missing/unmounted, no entries are marked missing and the cleanup action is hidden, and (d) all controls are keyboard-accessible, return focus to the trigger button (or `Add Folder…` when the cleanup button hides) on close, and pass layout invariants in DE/EN wide and narrow · Test: GUI-Smoke (wide/narrow, DE/EN)
