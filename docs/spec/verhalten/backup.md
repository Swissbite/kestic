# Backup, Konfiguration und Verlauf

Akzeptanzkriterien für Domänenmodell, Konfiguration, Quellen, Ausschluss-Regeln, Aufbewahrung, Backup-Ausführung, Lauf-Historie, Logs, Befehlstransparenz und Shell-Umgebung. Test-Isolation gemäss [test-strategy.md](../test-strategy.md); `<state>` = `$XDG_STATE_HOME/kestic`.

## Domänenmodell (M1-S01)

- **AC-M1-01-1** (F15) – *Gegeben* neues Backup und neues Ziel, *wenn* angelegt, *dann* erhält jedes eine ID aus 8 Zeichen Base32 (`[a-z2-7]{8}`); zwei nacheinander erzeugte IDs sind verschieden · Test: Unit
- **AC-M1-01-2** (F15) – *Gegeben* bestehendes Backup, *wenn* umbenannt oder Quelle geändert, *dann* bleibt die ID gleich · Test: Unit
- **AC-M1-01-3** (Glossar, P38) – *Gegeben* das Modell, *wenn* ein Lauf erzeugt wird, *dann* hat er genau eine Art aus `RunKind::Backup`, `RunKind::Maintenance`, `RunKind::Restore`, `RunKind::Meta`; Backup-Lauf gehört zu genau einem Backup; Restore-Lauf zu genau einem Ziel, mit Backup-Bezug nur, wenn der Snapshot einem Backup zugeordnet ist (fremde und verwaiste Snapshots: keiner); Wartungs- und Metadaten-Läufe zu genau einem Ziel; Status ist einer von `ausstehend`, `läuft`, `ok`, `Warnung`, `Fehler`, `abgebrochen`, `unterbrochen` · Test: Unit

## Config TOML (M1-S02)

- **AC-M1-02-1** (F13, NFR-03) – *Gegeben* Ziel und Backup, *wenn* Config gespeichert und geladen wird, *dann* sind alle Felder identisch (Roundtrip); Datei `$XDG_CONFIG_HOME/kestic/config.toml` mit `config_version` · Test: Unit
- **AC-M1-02-2** (NFR-03, FR-08) – *Gegeben* Ziel mit Repo-Passwort und REST-Zugangsdaten, *wenn* gespeichert, *dann* enthält `config.toml` keinen Secret-Wert, nur Secret-Referenzen · Test: Unit
- **AC-M1-02-3** (F13) – *Gegeben* `config.toml` mit unbekannter, höherer `config_version`, *wenn* geladen, *dann* lehnt Kestic sie mit Fehlermeldung ab und überschreibt sie nicht · Test: Unit

## Backup ausführen (M1-S07)

- **AC-M1-07-1** (FR-28) – *Gegeben* Backup `<backup-id>` mit einer Quelle, *wenn* es läuft, *dann* trägt der Snapshot genau den Tag `kestic:<backup-id>` · Test: Integration
- **AC-M1-07-2** (FR-28) – *Gegeben* erster Snapshot, *wenn* ein zweiter Lauf mit anderem `RESTIC_HOST` startet, *dann* findet restic den Parent (`--group-by tags`), Ausgabe ohne «no parent snapshot found» · Test: Integration
- **AC-M1-07-3** (F13) – *Gegeben* Ausschluss-Regel im Textfeld, *wenn* das Backup läuft, *dann* existiert `$XDG_STATE_HOME/kestic/excludes/<backup-id>.txt` mit diesen Regeln, wird per `--exclude-file` übergeben, ausgeschlossene Pfade fehlen im Snapshot · Test: Integration
- **AC-M1-07-4** (FR-28) – *Gegeben* zwei Backups auf dasselbe Ziel, je einmal gelaufen, *dann* liefert die Snapshot-Abfrage pro Backup nur Snapshots mit eigenem Tag · Test: Integration

## Lauf-Historie und Logs (M1-S08)

- **AC-M1-08-1** (FR-18) – *Gegeben* abgeschlossener Lauf, *wenn* der Daemon neu startet, *dann* zeigt die Historie den Lauf mit Zeit, Dauer, Status, Exit-Code; Daten unter `$XDG_STATE_HOME/kestic/` · Test: Integration
- **AC-M1-08-2** (FR-18, NFR-02) – *Gegeben* Lauf mit Repo- und REST-Passwort, *dann* kommt kein Secret-Wert in Log oder Historie vor · Test: Integration
- **AC-M1-08-3** (FR-34) – *Gegeben* ein Lauf, *wenn* gespeichert, *dann* enthält die Historie jeden ausgeführten restic-Befehl mit Zeitpunkt, Dauer, Exit-Code · Test: Integration
- **AC-M1-08-4** (F13) – *Gegeben* Backup mit 120 Läufen, davon 30 älter als 90 Tage (simulierte Uhr), *wenn* die Log-Aufbewahrung läuft, *dann* werden genau die Logs gelöscht, die älter als 90 Tage **und** nicht unter den letzten 100 Läufen sind (hier 20); die übrigen 100 bleiben · Test: Unit
- **AC-M1-08-5** (FR-18) – *Gegeben* ein abgeschlossener Backup-Lauf, *wenn* sein Detail öffnet, *dann* zeigt es Titel, Statuszeile und Tab «Ergebnis» gemäss [hauptbereiche.md](../ui/hauptbereiche.md) §7.8; Wartung, Restore und Metadaten folgen mit M3, M4 und M6 · Test: GUI-Smoke

## Lauf abbrechen und unterbrochene Läufe (M1-S10)

- **AC-M1-10-1** (FR-21) – *Gegeben* laufendes Backup, *wenn* «Abbrechen», *dann* erhält restic SIGTERM, endet, Lauf `abgebrochen` · Test: Integration
- **AC-M1-10-2** (FR-21) – *Gegeben* Lauf mit Status `läuft` in der Historie (Daemon hart beendet), *wenn* der Daemon neu startet, *dann* setzt er ihn auf `unterbrochen` · Test: Integration
- **AC-M1-10-3** (FR-21) – *Gegeben* laufendes Backup, *wenn* per «Abbrechen» (SIGTERM) beendet, *dann* liefert `restic list locks --no-lock` keinen Lock mehr (restic gibt ihn beim Aufräumen frei) · Test: Integration
- **AC-M1-10-4** (FR-21) – *Gegeben* veralteter exklusiver Lock (SIGKILL eines laufenden `restic check` oder Lock-Datei-Fixture mit Hostname des Testsystems und nicht laufender PID), *wenn* ein Backup-Lauf auf dasselbe Ziel startet, *dann* endet restic mit Exit 11 **[verifiziert, restic 0.19.1: per SIGKILL liegengebliebener exklusiver Lock von `check` blockiert `backup` und `forget` mit Exit 11 bis `restic unlock`]**, Kestic zeigt den Fehler gemäss Fehlertabelle; Anzeige mit Aktion `unlock` (FR-19) folgt in M3 · Test: Integration

## Befehlstransparenz (M1-S14)

- **AC-M1-14-1** (FR-34, F17) – *Gegeben* ein Lauf, *wenn* «Befehl kopieren», *dann* enthält die Zwischenablage den restic-Aufruf mit Binary-Pfad, allen Argumenten, `nice`/`ionice`, Pfad der Ausschluss-Datei und `RESTIC_PASSWORD_COMMAND='kestic secret get <ziel-id>'` · Test: Unit
- **AC-M1-14-2** (FR-34, NFR-02) – *Gegeben* REST-Ziel, *wenn* der Befehl erzeugt wird, *dann* enthält er `RESTIC_REST_PASSWORD="$(kestic secret get <ziel-id> rest)"`, keinen Secret-Wert im Klartext · Test: Unit
- **AC-M1-14-3** (FR-34) – *Gegeben* kopierter Befehl gegen Temp-Repo, *wenn* in einer Shell (mit Test-Secret-Service) ausgeführt, *dann* gleicher Exit-Code wie der Lauf in Kestic · Test: Integration
- **AC-M1-14-4** (K2) – *Gegeben* Expertenmodus aus, *wenn* ein Lauf angesehen wird, *dann* ist «Befehl anzeigen» im ⋮-Menü vorhanden und funktioniert wie mit Expertenmodus · Test: GUI-Smoke

## Ziel und Backup bearbeiten und entfernen (M1-S19)

- **AC-M1-19-1** (FR-56, U18) – *Gegeben* ein Backup, *wenn* Quelle oder Ausschluss-Regeln geändert und per `[Speichern]` gespeichert werden bzw. der Name im Dialog «Umbenennen» (ein Feld) bestätigt wird, *dann* ruft die GUI `UpdateBackup` auf, der Daemon schreibt `config.toml`, Backup-ID bleibt gleich · Test: D-Bus + GUI-Smoke
- **AC-M1-19-2** (FR-56, P39) – *Gegeben* Backup mit zwei Snapshots, *wenn* «Aus Kestic entfernen…», *dann* Bestätigungsdialog mit Folge «Die Snapshots bleiben im Ziel erhalten» (ohne Dry-Run); nach Bestätigung fehlt das Backup in `config.toml`, `restic snapshots --tag kestic:<backup-id>` liefert weiterhin 2 Snapshots · Test: Integration + GUI-Smoke
- **AC-M1-19-3** (FR-56, P39) – *Gegeben* Ziel ohne Backups, *wenn* «Ziel entfernen» bestätigt wird, *dann* fehlt es in `config.toml`, seine Secrets sind aus dem Secret Service entfernt, Repository unverändert (`restic snapshots` weiterhin Exit 0) · Test: Integration
- **AC-M1-19-4** (FR-56, P39) – *Gegeben* Ziel mit zugeordneten Backups, *wenn* «Ziel entfernen», *dann* verweigert Kestic mit Hinweis auf diese Backups (erst entfernen oder einem anderen Ziel zuweisen) · Test: D-Bus
- **AC-M1-19-5** (FR-56) – *Gegeben* Bestätigungsdialog «Aus Kestic entfernen…» bzw. «Ziel entfernen», *wenn* abgebrochen, *dann* `config.toml` und Secret Service unverändert · Test: D-Bus
- **AC-M1-19-6** (FR-56, U18) – *Gegeben* REST-Ziel, *wenn* Adresse oder Zugangsdaten geändert und gespeichert werden, *dann* zuerst Verbindungstest (Vorab-Check P32, Passwortprüfung); nur bei Erfolg `UpdateDestination` und Speichern, sonst alte Verbindung unverändert und Fehler angezeigt; der Repo-ID-Abgleich (P42) kommt mit M5-S09 · Test: Integration
- **AC-M1-19-7** (U18) – *Gegeben* Backup- oder Ziel-Editor mit ungespeicherten Änderungen, *wenn* verlassen, *dann* Rückfrage «Änderungen speichern?» mit `[Speichern]` und `[Verwerfen]`; bis zum Speichern ist `config.toml` unverändert · Test: GUI-Smoke + D-Bus

## Backup einem anderen Ziel zuweisen (M1-S22)

- **AC-M1-22-1** (FR-56) – *Gegeben* Backup mit zwei Snapshots in Ziel A und Ziel B, *wenn* Ziel B zugewiesen und gespeichert wird, *dann* findet der nächste Lauf in B keinen Parent und legt dort den ersten Snapshot der Reihe `kestic:<backup-id>` an; in A liefert `restic snapshots --tag kestic:<backup-id>` weiterhin 2 · Test: Integration
- **AC-M1-22-2** (FR-56, P39) – *Gegeben* A hatte nur dieses Backup, *wenn* es B zugewiesen ist, *dann* lässt sich A über «Ziel entfernen» entfernen · Test: D-Bus
- **AC-M1-22-3** (FR-56, FR-49) – *Gegeben* A enthält Metadaten-Snapshots `kestic-meta:<backup-id>`, *wenn* das Backup B zugewiesen wird, *dann* bleiben sie in A unverändert (`restic snapshots --tag kestic-meta:<backup-id>` gleiche Anzahl), und eine mit A verbundene Kestic-Instanz bietet das Backup gemäss FR-49 zum Übernehmen an · Test: Integration (FR-49-Teil ab M6)
- **AC-M1-22-4** (FR-56) – *Gegeben* Backup `b1` wurde von Ziel A nach B zugewiesen und A ist weiter eingerichtet, *wenn* die Snapshot-Liste von `b1` öffnet, *dann* zeigt sie die Snapshots auf B und einen Abschnitt «Frühere Snapshots auf ‹A›» mit den alten Snapshots (Wiederherstellen daraus ab M4); nach Entfernen von A entfällt der Abschnitt · Test: Integration + GUI-Smoke
- **AC-M1-22-5** (FR-56) – *Gegeben* die Seite «Ziel» eines Backups, *wenn* sie öffnet, *dann* listet sie das aktuelle und die übrigen Ziele ohne Vorauswahl ([nebenseiten.md](../ui/nebenseiten.md) §8.8), und «Ziel wechseln…» ist erst nach der Wahl eines anderen Ziels aktiv · Test: GUI-Smoke

## Ausschluss-Regeln Modell und Exclude-Datei (M2-S01)

- **AC-M2-01-1** (FR-02, F13) – *Gegeben* Backup mit Ausschluss-Regeln, *wenn* ein Lauf startet, *dann* liegt die Exclude-Datei unter `<state>/excludes/<backup-id>.txt`, und der restic-Aufruf enthält `--exclude-file` mit genau diesem Pfad · Test: Unit
- **AC-M2-01-2** (FR-02; Globs, Negation und Env-Expansion verhalten sich wie in [restic-integration.md](../restic-integration.md), ebenso AC-M2-01-3 bis -05) – *Gegeben* Quelle mit `a/.git/x`, `proj/b/.git/y`, `a/f.txt` und Regel `.git`, *wenn* gesichert, *dann* enthält der Snapshot `a/f.txt` und keinen `.git`-Pfad auf irgendeiner Ebene · Test: Integration (Temp-Repo)
- **AC-M2-01-3** (FR-02) – *Gegeben* Regel `**/build/**`, *wenn* gesichert, *dann* fehlen alle Dateien unter jedem `build`-Ordner, `build.txt` bleibt · Test: Integration (Temp-Repo)
- **AC-M2-01-4** (FR-02) – *Gegeben* Expertenregel `$TESTROOT/src/excl` und gesetztes `TESTROOT`, *wenn* gesichert, *dann* fehlt `src/excl` (Env-Variable in der Exclude-Datei expandiert) · Test: Integration (Temp-Repo)
- **AC-M2-01-5** (FR-02) – *Gegeben* Regeln `dir/*` und `!dir/inner`, *wenn* gesichert, *dann* ist `dir/inner/` im Snapshot, `dir/other.txt` nicht · Test: Integration (Temp-Repo)
- **AC-M2-01-6** (FR-02, negativ) – *Gegeben* Expertenregel `.*\.txt$`, *wenn* gesichert, *dann* sind alle `.txt`-Dateien im Snapshot (kein Regex), und Kestic übersetzt die Regel nicht stillschweigend in einen Glob · Test: Integration (Temp-Repo)
- **AC-M2-01-7** (FR-02, P8) – *Gegeben* `HOME=/home/alt` und einfache Ordner-Regel für `/home/alt/Downloads`, *wenn* die Exclude-Datei erzeugt wird, *dann* enthält sie `$HOME/Downloads` · Test: Unit
- **AC-M2-01-9** (FR-02, P8) – *Gegeben* einfache Ordner-Regel für `/media/daten/tmp` (ausserhalb `$HOME`), *dann* enthält die Exclude-Datei `/media/daten/tmp` als absoluten, verankerten Pfad · Test: Unit
- **AC-M2-01-10** (FR-02, P8) – *Gegeben* Exclude-Datei mit `$HOME/Downloads`, erzeugt unter `HOME=/home/alt`, *wenn* sie mit `HOME=/home/neu` und Quelle `/home/neu` verwendet wird, *dann* fehlt `/home/neu/Downloads` im Snapshot · Test: Integration (Temp-Repo, `HOME` je Lauf auf Tempdir)
- **AC-M2-01-8** (FR-02, negativ) – *Gegeben* Expertenregel mit Komma oder Leerzeichen im Pfad, *wenn* die Exclude-Datei erzeugt wird, *dann* steht sie unverändert auf eigener Zeile und schliesst genau diesen Pfad aus · Test: Integration (Temp-Repo)

## Ausschluss-Regeln GUI (M2-S02)

- **AC-M2-02-1** (FR-02, F12) – *Gegeben* Expertenmodus aus, *wenn* der Editor öffnet, *dann* Ordner-Regeln editierbar und «Ordner hinzufügen» über die Ordner-Auswahl (#549) · Test: GUI-Smoke (offscreen + Screenshot)
- **AC-M2-02-2** (F12) – *Gegeben* 2 Ordner-Regeln und 3 Expertenregeln, Expertenmodus aus, *wenn* der Editor öffnet, *dann* 2 Ordner-Regeln editierbar und «weitere Regeln (3)» schreibgeschützt mit Link in den Expertenmodus · Test: GUI-Smoke
- **AC-M2-02-3** (E16) – *Gegeben* Expertenmodus ein, *wenn* der Editor öffnet, *dann* sind alle Regeln als Text in voller restic-Syntax editierbar; derselbe Schalter «Expertenmodus» wie für die Befehlstransparenz (FR-34) · Test: GUI-Smoke (offscreen + Screenshot)
- **AC-M2-02-4** (NFR-09) – *Gegeben* Editor in beiden Modi, *wenn* nur Tastatur (Tab, Enter, Leertaste, Esc), *dann* Regel hinzufügen, ändern, entfernen, speichern möglich; jedes Bedienelement mit zugänglichem Namen · Test: GUI-Smoke + manuell
- **AC-M2-02-5** (FR-02, F14) – *Gegeben* geänderte Regel, *wenn* gespeichert, *dann* schreibt der Daemon `config.toml` und erzeugt die Exclude-Datei neu; die GUI schreibt keine Datei · Test: D-Bus (dbus-run-session)
- **AC-M2-02-6** (U18) – *Gegeben* geänderte Ausschluss-Regeln, *wenn* `[Speichern]`, *dann* ruft die GUI per D-Bus `UpdateBackup` auf; der Zwischenstand lebt bis dahin nur in der GUI, `config.toml` unverändert; lehnt `core` ab, zeigt die GUI den Fehler und behält den Zwischenstand · Test: D-Bus (dbus-run-session)
- **AC-M2-02-7** (U18) – *Gegeben* ungespeicherte Änderungen, *wenn* der Editor verlassen wird, *dann* Rückfrage «Änderungen speichern?» mit `[Speichern]` und `[Verwerfen]`; ohne Änderungen keine Rückfrage · Test: GUI-Smoke

## Hinweis wirkungslose Negation (M2-S03)

- **AC-M2-03-1** (FR-02) – *Gegeben* Regeln `dir` und `!dir/inner`, *wenn* der Editor prüft, *dann* Hinweis bei `!dir/inner`, dass die Negation unter ganz ausgeschlossenem Ordner nicht wirkt, mit Vorschlag `dir/*` · Test: Unit + GUI-Smoke
- **AC-M2-03-2** (FR-02, negativ) – *Gegeben* `dir/*` und `!dir/inner`, *dann* kein Hinweis · Test: Unit
- **AC-M2-03-3** (FR-02) – *Gegeben* Hinweis angezeigt, *wenn* trotzdem gespeichert wird, *dann* wird gespeichert (Hinweis, keine Sperre) · Test: Unit

## Vorschau / Dry-Run (M2-S04)

- **AC-M2-04-1** (FR-17) – *Gegeben* Quelle mit bekannten Dateien und Ausschluss-Regeln, *wenn* «Vorschau», *dann* stimmen Liste und Gesamtgrösse mit `restic backup --dry-run -vv` (gleiche Argumente) überein; kein Snapshot entsteht · Test: Integration (Temp-Repo)
- **AC-M2-04-2** (FR-17) – *Gegeben* Backup ohne Snapshot im Ziel, *wenn* die Vorschau läuft, *dann* Grössenschätzung für das erste Backup · Test: Integration (Temp-Repo)
- **AC-M2-04-3** (FR-17, P32, negativ) – *Gegeben* REST-Ziel mit gestopptem `rest-server`, *wenn* «Vorschau», *dann* scheitert der Vorab-Check (Connect-Timeout 10 s), kein restic-Prozess, spätestens 15 s nach dem Klick «Ziel nicht erreichbar» gemäss FR-37 · Test: Integration (gestoppter `rest-server`, Zeitmessung)

## Aufbewahrung Modell und Validierung (M2-S05)

- **AC-M2-05-1** (FR-05) – *Gegeben* je eine Regel `--keep-last`, `--keep-hourly`, `--keep-daily`, `--keep-weekly`, `--keep-monthly`, `--keep-yearly` mit Zahl und «unbegrenzt», *wenn* `forget` gebaut wird, *dann* Option mit `n` bzw. `unlimited` · Test: Unit
- **AC-M2-05-2** (FR-05) – *Gegeben* je eine Regel `--keep-within`, `--keep-within-hourly/-daily/-weekly/-monthly/-yearly` mit `30d`, `6m`, `2y`, *dann* Dauer unverändert im Aufruf; ungültige Dauer `30x` abgewiesen · Test: Unit
- **AC-M2-05-3** (FR-05) – *Gegeben* Vorlage «Standard», *dann* `--keep-daily 7 --keep-weekly 4 --keep-monthly 12` · Test: Unit
- **AC-M2-05-4** (FR-05, negativ) – *Gegeben* keine Regel, *wenn* gespeichert, *dann* lehnt `core` mit Meldung ab, Config unverändert · Test: Unit
- **AC-M2-05-5** (FR-05, negativ) – *Gegeben* beliebige gültige Aufbewahrung, *dann* enthält `forget` nie `--unsafe-allow-remove-all` · Test: Unit
- **AC-M2-05-6** (FR-05) – *Gegeben* Backup `<backup-id>`, *dann* enthält `forget` `--tag kestic:<backup-id> --group-by tags` und trifft keinen Snapshot mit `kestic-meta:<backup-id>` oder eines anderen Backups · Test: Integration (Temp-Repo mit zwei Backups + Metadaten-Snapshot)
- **AC-M2-05-7** (FR-05) – *Gegeben* je ein Snapshot (per `--time`, 12:00) am 2026-11-01, 02, 03, 04 und 2026-11-12, 13, 14, 15 (Lücke 5.–11. November), *wenn* `forget --dry-run` mit `--keep-daily 7` bzw. `--keep-within-daily 7d`, *dann* behält `--keep-daily 7` die 7 jüngsten Tage mit Snapshots (15., 14., 13., 12., 4., 3., 2.; entfernt 1.) und `--keep-within-daily 7d` nur Tage innerhalb 7 Tagen vor dem neuesten (15., 14., 13., 12.; entfernt 1.–4.) · Test: Integration (Temp-Repo)
- **AC-M2-05-8** (FR-05) – *Gegeben* neuester Snapshot 60 Tage alt und `--keep-within 30d`, *wenn* `forget` läuft, *dann* bleibt der neueste (Zeitraum ab neuestem Snapshot, nicht ab jetzt) · Test: Integration (Temp-Repo)

## Aufbewahrung GUI und Vorschau (M2-S06)

- **AC-M2-06-1** (FR-05) – *Gegeben* Aufbewahrungs-Editor, *wenn* geöffnet, *dann* «nach Anzahl» und «nach Zeitraum» kombinierbar plus Vorlagen; bei `täglich` erklärt ein Text «die letzten n täglichen Snapshots» vs. «tägliche der letzten n Tage» · Test: GUI-Smoke
- **AC-M2-06-2** (FR-05, NFR-08, P41) – *Gegeben* geänderte Aufbewahrung und Ziel mit Snapshots, *wenn* «Vorschau», *dann* pro Snapshot «behalten» mit Grund (aus «Reasons» von `forget --dry-run --no-lock`) oder «entfernen»; im Repo wird nichts gelöscht · Test: Integration (Temp-Repo) + GUI-Smoke
- **AC-M2-06-3** (NFR-08, P10) – *Gegeben* Vorschau würde 5 Snapshots entfernen, *wenn* gespeichert, *dann* Bestätigung «5 Snapshots werden beim nächsten Lauf entfernt, nicht rückgängig»; ohne Bestätigung bleibt die alte Aufbewahrung · Test: GUI-Smoke
- **AC-M2-06-5** (NFR-08, P10, negativ) – *Gegeben* Vorschau entfernt keinen Snapshot, *wenn* gespeichert, *dann* keine Bestätigung; ein späteres `forget` nach einem Backup mit derselben Aufbewahrung fragt nicht erneut · Test: GUI-Smoke + Integration
- **AC-M2-06-4** (NFR-09) – *Gegeben* Aufbewahrungs-Editor, *wenn* nur Tastatur, *dann* Felder, Vorlagen, Vorschau und Bestätigung erreichbar · Test: GUI-Smoke + manuell
- **AC-M2-06-6** (NFR-08, P41) – *Gegeben* laufendes Backup auf demselben Ziel (nicht-exklusiver Lock, z. B. `restic backup --stdin` mit langsamer Quelle), *wenn* «Vorschau», *dann* Ergebnis statt Exit 11; Aufruf enthält `--no-lock` · Test: Integration (Temp-Repo)
- **AC-M2-06-7** (U18) – *Gegeben* geänderte Aufbewahrungsregeln, *wenn* `[Speichern]`, *dann* `UpdateBackup` per D-Bus, `core` validiert, erst danach steht die Änderung in `config.toml`; vorher unverändert · Test: D-Bus (dbus-run-session)
- **AC-M2-06-8** (U18) – *Gegeben* ungespeicherte Änderungen, *wenn* der Editor verlassen wird, *dann* Rückfrage «Änderungen speichern?» mit `[Speichern]` und `[Verwerfen]`; «Verwerfen» lässt `config.toml` unverändert · Test: GUI-Smoke

## `forget` nach Backup, Teilerfolg (M2-S07)

- **AC-M2-07-1** (FR-05, F4) – *Gegeben* Backup endet mit Exit 0, *dann* folgt `forget --tag kestic:<backup-id> --group-by tags` mit den Regeln, Lauf `ok` · Test: Integration (Temp-Repo)
- **AC-M2-07-2** (F4) – *Gegeben* Backup endet mit Exit 3, *dann* läuft `forget` trotzdem, Lauf `Warnung` · Test: Integration (Temp-Repo, unlesbare Datei per `chmod 000`; nicht als root, sonst übersprungen)
- **AC-M2-07-3** (F4, P11) – *Gegeben* ein zweiter laufender `restic backup --stdin` (langsame Quelle) hält einen **nicht-exklusiven** Lock, *wenn* das Kestic-Backup läuft, *dann* `backup` Exit 0, anschliessendes `forget` Exit 11, Lauf `Warnung`, Backup im Zustand als «forget offen» vermerkt · Test: Integration (Temp-Repo, Fremd-Backup als Lock-Halter)
- **AC-M2-07-4** (F4) – *Gegeben* Backup mit «forget offen», *wenn* der nächste Backup- oder Wartungslauf am Ziel läuft, *dann* wird `forget` ausgeführt und die Markierung gelöscht · Test: Integration (Temp-Repo)
- **AC-M2-07-5** (F4, negativ) – *Gegeben* Backup endet mit Exit 1, *dann* kein `forget`, Lauf `Fehler` · Test: Integration (Temp-Repo)

## Exit 3: nicht gelesene Dateien (M2-S08)

- **AC-M2-08-1** (F4) – *Gegeben* Datei ohne Leserecht (`chmod 000`) in der Quelle, *wenn* das Backup mit Exit 3 endet, *dann* listet das Lauf-Detail genau diesen Pfad unter «nicht gelesene Dateien» · Test: Integration (Temp-Repo; nicht als root, sonst übersprungen)
- **AC-M2-08-2** (F4) – *Gegeben* Liste aus AC-M2-08-1, *wenn* «zu Ausschluss-Regeln hinzufügen», *dann* enthält das Backup eine Regel für den Pfad, der nächste Lauf endet ohne diese Warnung · Test: Integration + GUI-Smoke

## Quellen-Prüfung und Laufwerk (M2-S09)

- **AC-M2-09-1** (FR-29) – wie AC-M1-23-1, zusätzlich für Laufwerk-Quellen: *Gegeben* Quelle vom Typ «Laufwerk» nicht eingehängt, mit fremder FS-UUID bzw. leer, *wenn* das Backup in GUI oder Tray angezeigt wird, *dann* ist «Jetzt sichern» deaktiviert, Grund («Laufwerk nicht eingehängt», «anderes Laufwerk», «Quelle leer») daneben und im Tooltip; kein restic-Prozess · Test: GUI-Smoke + D-Bus (Mount-Fake)
- **AC-M2-09-2** (FR-29, FR-30) – wie AC-M1-09-6/-7, zusätzlich für Laufwerk-Quellen: *Gegeben* Laufwerk bei Anzeige eingehängt, vor dem Klick ausgehängt, *wenn* «Jetzt sichern» geklickt wird, *dann* `ManualRunBlocked` mit Grund `source_unavailable`, kein restic-Prozess · Test: D-Bus (Mount-Fake)
- **AC-M2-09-3** (F10) – *Gegeben* Quelle auf anderem Dateisystem als `/` bzw. `$HOME` laut `/proc/self/mountinfo` (auch Unterordner davon) mit Blockgerät, *wenn* das Backup angelegt wird, *dann* Quellentyp «Laufwerk» und FS-UUID des Geräts gespeichert (über `blkid` bzw. udev, nicht aus mountinfo) · Test: Unit (simuliertes Mountinfo + Geräte-Fake)
- **AC-M2-09-7** (F10) – *Gegeben* Quelle auf Dateisystem ohne UUID (sshfs, NFS, tmpfs laut mountinfo), *wenn* angelegt, *dann* Quellentyp «Laufwerk», Kennung = Mount-Quelle + Dateisystemtyp (z. B. `nas:/fotos` + `nfs4`) · Test: Unit (simuliertes Mountinfo)
- **AC-M2-09-4** (F10, FR-29) – *Gegeben* Quellentyp «Laufwerk» und manueller Lauf, *wenn* vorher (a) nicht eingehängt, (b) andere UUID bzw. andere Mount-Quelle/anderer Typ oder (c) Mountpoint leer, *dann* in jedem Fall kein restic-Prozess, Meldung «Quelle nicht verfügbar» mit dem jeweiligen Fall · Test: Unit (simuliertes Mountinfo + Geräte-Fake + Temp-Verzeichnis, drei Fälle)
- **AC-M2-09-5** (FR-29, negativ) – *Gegeben* leerer, nicht eingehängter Mountpoint als Quelle (ohne Prüfung entstünde laut restic ein 0-B-Snapshot mit Exit 0), *dann* ruft Kestic kein `backup` auf · Test: Integration (Temp-Repo, leerer Ordner als «Laufwerk»)
- **AC-M2-09-6** (F10) – *Gegeben* Quellentyp «Ordner» auf demselben Dateisystem wie `$HOME`, leer, *dann* läuft das Backup normal (Leer-Prüfung nur für «Laufwerk») · Test: Integration

## Verschachtelte Quellen (M2-S10)

- **AC-M2-10-1** (FR-31) – *Gegeben* Backup `~` auf Ziel Z, *wenn* Backup `~/Bilder` auf Z angelegt wird, *dann* Warnung «`~/Bilder` ist bereits in Backup `~` enthalten»; Speichern bleibt möglich · Test: Unit + GUI-Smoke
- **AC-M2-10-2** (FR-31, negativ) – *Gegeben* dieselben Quellen auf verschiedenen Zielen, *dann* keine Warnung · Test: Unit
- **AC-M2-10-3** (FR-31, negativ) – *Gegeben* `/data/foto` und `/data/fotos`, *dann* keine Warnung (Vergleich nach Pfadkomponenten, nicht Zeichenkette) · Test: Unit

## Übersicht der effektiven Konfiguration (M2-S11)

- **AC-M2-11-1** (FR-04) – *Gegeben* vollständig konfiguriertes Backup, *wenn* die Übersicht öffnet, *dann* zeigt sie Quelle, Quellentyp, Ziel, alle Ausschluss-Regeln (inkl. Expertenregeln), Aufbewahrung als Klartext, Optionen und Pfad der Exclude-Datei · Test: GUI-Smoke (Screenshot)
- **AC-M2-11-2** (FR-04, NFR-02) – *Gegeben* Übersicht, *dann* keine Secret-Werte, nur Hinweise wie «Passwort in KWallet» · Test: GUI-Smoke
- **AC-M2-11-3** (manuell) – Verständlichkeit von Ausschluss- und Aufbewahrungs-Editor durch eine Person ohne restic-Kenntnisse geprüft · Test: manuell (→ `manual-acceptance.md`)

## Log-Ansicht aufbereiten (M6-S12)

- **AC-M6-12-1** (FR-18, NFR-10, NFR-02) – *Gegeben* ein Lauf mit restic-JSON-Zeilen (`verbose_status`, `status`, `summary`, `error`/`exit_error`, `forget`), *wenn* die Log-Ansicht im Lauf-Detail geöffnet wird, *dann* (a) zeigt sie verständliche, übersetzte Textzeilen statt roher JSON-Blöcke, (b) fallen unbekannte Message-Typen tolerant auf einen lesbaren Fallback zurück, und (c) bleiben Secrets redacted · Test: Unit + GUI-Smoke
- **AC-M6-12-2** (FR-18) – *Gegeben* Filter `[Alle ▾]` (Alle · Warnungen · Fehler) und Suchfeld in der Log-Ansicht, *wenn* nach Schweregrad oder Suchbegriff gefiltert wird, *dann* (a) filtert Kestic anhand des strukturierten Log-Levels und des angezeigten Texts, und (b) nicht per Substring-Suche im rohen JSON · Test: Unit + GUI-Smoke
- **AC-M6-12-3** (FR-18) – *Gegeben* «Log kopieren» bzw. aktiver Expertenmodus, *wenn* der Benutzer das Log kopiert oder Rohdaten prüft, *dann* (a) ist das kopierte Log direkt lesbar und frei von Secrets, und (b) bleibt das Roh-Log weiterhin über «Log-Datei öffnen» (bzw. optional im Expertenmodus) zugänglich · Test: Unit + GUI-Smoke
- **AC-M6-12-4** (FR-18, #66) – *Gegeben* ein Wartungslauf mit `prune --json` (restic ab 0.20.0), *wenn* das Lauf-Detail «Ergebnis» zeigt, *dann* (a) steht eine Tabelle mit den Zeilen umgepackt, entfernt, gelöscht, insgesamt freigegeben, verbleibend und unbenutzt nach `prune` und den Spalten Blobs und Grösse, (b) zeigt `forget` die entfernten Snapshots und `check` die Zahl der Fehler, und (c) zeigt Kestic bei restic 0.18 und 0.19 (kein `prune --json`) den Text wie bisher, ohne Tabelle und ohne weitere Textzeilen zu parsen · Test: Unit (JSON-Fixture) + Integration (0.18.0 und aktuelle Version)
- **AC-M6-12-5** (FR-18, #66) – *Gegeben* ein Lauf mit Fortschrittszeilen, Warnungen und Fehlern, *wenn* der Tab «Protokoll» offen ist, *dann* (a) ist jede Meldung eine Zeile mit Zeit, Schweregrad und Text, (b) sind Fortschrittszeilen (`[0:01] 100.00% …`) zu je einer Zeile pro Phase verdichtet, (c) sind Warnungen und Fehler hervorgehoben (neben der Farbe auch durch Icon oder Text), und (d) ist die letzte Zeile am unteren Rand nicht halb abgeschnitten (bei Layout-Fehler beheben, sonst Scroll-Position nachweisen) · Test: GUI-Smoke + Unit
- **AC-M6-12-6** (NFR-09, UX-Review #107, A-29) – *Gegeben* eine Zeile des Protokolls mit Schweregrad Warnung oder Fehler, *wenn* ihr `Accessible.name` gelesen wird, *dann* (a) beginnt er mit dem Schweregrad als Wort («Warnung: …», «Fehler: …») · Test: GUI-Smoke

## Aufbewahrung und Snapshots mit mehreren Kestic-Tags (#152) (M6-S17)

- **AC-M6-17-1** (#152, FR-05, AC-M4-07-6) – *Gegeben* zwei Backups `b1`, `b2` und zwei von Hand mit `kestic:b1` und `kestic:b2` getaggte Snapshots, der ältere davon mit der Regel `--keep-last 1`, *wenn* die Aufbewahrung von `b1` läuft, *dann* (a) bleiben beide Snapshots erhalten, und (b) steht keiner auf der Liste der zu entfernenden Snapshots · Test: Integration (0.18.0 und aktuelle Version)
- **AC-M6-17-2** (#152) – *Gegeben* die Aufbewahrung eines Backups, *wenn* sie läuft, *dann* (a) ruft Kestic zuerst `forget --dry-run --json` mit den Regeln und `--tag kestic:<id> --group-by tags` auf, (b) streicht aus der Entfernen-Liste jeden Snapshot mit mehr als einem `kestic:`-Tag, (c) ruft genau einmal `restic forget <id…>` mit den verbleibenden Snapshot-IDs auf, und (d) ruft bei leerer Liste kein `forget` auf · Test: Integration (Aufrufprotokoll)
- **AC-M6-17-3** (#152, FR-05) – *Gegeben* die Vorschau der Aufbewahrung, *wenn* sie Snapshots zeigt, *dann* (a) erscheinen Snapshots mit mehreren Kestic-Tags als «behalten», und (b) ist die Liste der zu entfernenden IDs in Vorschau und tatsächlichem Lauf dieselbe (gleiche Funktion) · Test: Integration
- **AC-M6-17-4** (#152, FR-34) – *Gegeben* «Befehl anzeigen» und die Historie, *wenn* die Aufbewahrung gelaufen ist, *dann* (a) zeigen sie beide Aufrufe (`forget --dry-run --json …` und `forget <id…>`) mit Zeitpunkt und Exit-Code, und (b) enthält der angezeigte Befehl keine Secrets · Test: Integration + D-Bus

## Opt-in-Aufbewahrung für nicht zugeordnete Snapshots am Ziel (#547)

- **AC-M8-547-1** (#547) – *Gegeben* `Destination.untagged_retention`, *wenn* `config.toml` geladen oder validiert wird, *dann* (a) ist sie standardmässig deaktiviert (`enabled = false`, `tag_filter = None`, Standard-Policy) und bestehende v4-Konfigurationen laden ohne Migration, (b) lehnt `core` leere/Whitespace-Tags sowie Tags mit Präfix `kestic:` oder `kestic-meta:` ab, und (c) erhält `DestinationInput` eine bestehende `untagged_retention` bei Ziel-Bearbeitungen · Test: Unit (`core`)
- **AC-M8-547-2** (#547) – *Gegeben* eine aktivierte `untagged_retention`, *wenn* der `forget`-Plan erstellt und ausgewertet wird, *dann* (a) nutzt der Plan `--group-by host,paths` (nie `--group-by tags`, nie `--unsafe-allow-remove-all`) sowie optional `--tag <custom>`, und (b) schliesst der `core`-Filter jeden Snapshot mit `kestic:*`- oder `kestic-meta:*`-Tag strikt aus · Test: Unit (`core`)
- **AC-M8-547-3** (#547) – *Gegeben* eine Ziel-Wartung mit aktivierter `untagged_retention`, *wenn* `RunDestinationMaintenance` läuft, *dann* (a) führt sie vor `prune` die Bereinigung der nicht zugeordneten Snapshots aus (und überspringt sie bei deaktivierter Option), (b) teilt `forget <id…>` ab > 1000 IDs in Blöcke zu je 1000 auf, und (c) lässt `kestic:*`- und `kestic-meta:*`-Snapshots unberührt · Test: Integration (`daemon`)

## Seite «Aufbewahrung» ohne Scrollen, Fenstergrösse merken (#218) (M6-S28)

- **AC-M6-28-1** (FR-05, #218) – *Gegeben* die Standardfenstergrösse, *wenn* die Seite «Aufbewahrung» im Backup-Detail offen ist, *dann* (a) sind alle Regeln beider Arten (Letzte/Alle, Stündlich, Täglich, Wöchentlich, Monatlich, Jährlich) ohne Scrollen sichtbar, in Deutsch und Englisch, (b) stehen sie in einer Tabelle mit den Einheiten als Zeilen und den Spaltengruppen «Nach Anzahl» (Anzahl, «alle») und «Nach Zeitraum» (Menge, Einheit), und (c) hat die Seite keine aktive Scrollleiste (Inhaltshöhe ≤ Seitenhöhe) · Test: GUI-Smoke (Screenshot de/en)
- **AC-M6-28-2** (#218) – *Gegeben* der schmale Modus (unter dem Umbruchpunkt von 35 Rastereinheiten), *wenn* die Seite offen ist, *dann* (a) stehen die Spaltengruppen untereinander, und (b) ist keine Beschriftung abgeschnitten · Test: GUI-Smoke
- **AC-M6-28-3** (NFR-09, #218) – *Gegeben* die Seite, *wenn* die Fokuskette per Tab durchlaufen wird, *dann* (a) folgt sie der sichtbaren Ordnung (Zeile für Zeile, links nach rechts) · Test: GUI-Smoke
- **AC-M6-28-4** (#218) – *Gegeben* eine Fenstergrösse, *wenn* Kestic beendet und neu gestartet wird, *dann* (a) steht die Grösse unter `~/.local/state/kestic/`, (b) stellt Kestic sie beim Start wieder her, (c) setzt Kestic die Position nur dort, wo die Plattform es erlaubt (nicht unter Wayland), und (d) gilt ohne gespeicherten oder bei unbrauchbarem Wert (kleiner als die Mindestgrösse) die Standardgrösse · Test: GUI-Smoke + Unit
- **AC-M6-28-5** (#218) – *Gegeben* die übrigen Bearbeiten-Seiten (Zeitplan, Laufbedingungen, Ausschluss-Regeln), *wenn* sie in der Standardgrösse offen sind, *dann* (a) zeigt der Screenshot jeder Seite alle Felder ohne Scrollen, ausser bei den Ausschluss-Regeln (wachsende Liste); braucht eine andere Seite Scrollen, wird die Standardhöhe auf ca. 47 Rastereinheiten (≈ 860 px) erhöht und [ui/struktur.md](../ui/struktur.md) §4.3 entsprechend geändert · Test: GUI-Smoke

## Aufbewahrung als Zeitachse (#185) (M6-S29)

- **AC-M6-29-1** (FR-05, #185) – *Gegeben* die Regeln im Formular und der konfigurierte Zeitplan des Backups über zwei Jahre (bei `ManualOnly` ein Backup pro Tag als Rückfall), *wenn* eine Regel geändert wird, *dann* (a) berechnet `core` ohne Repository, welche Snapshots bleiben und welche Regel jeden hält, und (b) aktualisiert sich die Zeitachse bei jeder Änderung im Formular · Test: Unit + GUI-Smoke
- **AC-M6-29-2** (FR-05, #185) – *Gegeben* ein Temp-Repo mit rückdatierten Snapshots (`restic backup --time`) und dieselben Regeln, *wenn* die Simulation und `forget --dry-run --json` laufen, *dann* (a) stimmt die Menge der behaltenen und der entfernten Snapshots überein, und (b) stimmen die Regeln, die jeden Snapshot halten, mit den Gründen von restic überein (Regeln nach Anzahl und nach Zeitraum) · Test: Integration (0.18.0 und aktuelle Version)
- **AC-M6-29-3** (FR-05, #185) – *Gegeben* ein Ziel mit Snapshots, *wenn* die Seite «Aufbewahrung» die Vorschau zeigt, *dann* (a) zeigt dieselbe Darstellung, was bleibt und was entfernt wird (gestrichelt), mit den Gründen pro Snapshot aus `forget --dry-run --json`, und (b) geschieht das vor «Speichern» · Test: Integration + GUI-Smoke
- **AC-M6-29-4** (FR-05, NFR-09, #185) – *Gegeben* die Zeitachse, *wenn* sie gezeigt wird, *dann* (a) ist sie gestaucht (die letzte Woche breit, das Jahr davor schmal) mit «jetzt» rechts, (b) hat jede Regel eine eigene beschriftete Spur, in der die Einheit durch Farbe aus dem Plasma-Theme und Strichhöhe und die Art durch das Band erkennbar ist (Zeitraum gefüllt, Anzahl nur umrandet), nie Farbe allein, (c) zeigt ein Band, wie weit die Regel zurückreicht, (d) zeigt eine oberste Spur alle Snapshots, und (e) zeigt Hover bzw. Fokus Datum und Gründe; ein Snapshot kann für mehrere Regeln zählen, der neueste für alle · Test: GUI-Smoke (Screenshot hell und dunkel) + Unit (Lage der Marken)
- **AC-M6-29-5** (NFR-09, #185) – *Gegeben* die Zeitachse, *wenn* ein Screenreader die Seite liest, *dann* (a) steht unter dem Diagramm ein Satz mit der simulierten Häufigkeit und den Zahlen je Regel («Mit einem Backup pro Tag bleiben 20 Snapshots: 7 tägliche, 2 wöchentliche …»), (b) gibt es «Als Liste anzeigen…», und (c) ist das Diagramm selbst für Screenreader Dekoration (`Accessible.ignored`) · Test: GUI-Smoke
- **AC-M6-29-6** (FR-05, NFR-09, #594) – *Gegeben* ein Backup mit stündlichem Zeitplan (`EveryNHours`, z. B. alle 2 Stunden mit `keep_within_hourly: 24h`) oder gröberem Zeitplan (`Weekly`, `EveryNDays`, `SpecificWeekdays`), *wenn* die Seite «Aufbewahrung» die Beispiel-Zeitachse zeigt, *dann* (a) simuliert `core` die Zeitpunkte des jeweiligen Zeitplans über zwei Jahre (alle 2 Stunden behält 12 stündliche Snapshots unter striktem `>`) und bleibt bei stündlicher Ausführung mit `Unlimited` reaktionsfähig, (b) spiegeln die Marken im Diagramm diese Snapshots wider, und (c) nennt der Satz unter dem Diagramm die simulierte Häufigkeit sprachlich passend in DE und EN · Test: Unit + GUI-Smoke

## Quelle enthält ein Repository (#107, B4) (M6-S46)

- **AC-M6-46-1** (FR-02, #107, B4) – *Gegeben* ein Backup mit Quelle `$HOME` und lokalem Ziel unter `$HOME/Backups/repo`, *wenn* gesichert wird, *dann* (a) enthält die erzeugte Ausschluss-Datei das Repository dieses Ziels, (b) enthält der Snapshot keine Datei des Repositorys, und (c) zeigt «Befehl anzeigen» die Regel · Test: Integration
- **AC-M6-46-2** (FR-02, #107, B4) – *Gegeben* der Editor der Ausschluss-Regeln dieses Backups, *wenn* er gezeigt wird, *dann* (a) steht die Regel schreibgeschützt als «Repository dieses Ziels (automatisch)», (b) lässt sie sich nicht entfernen, und (c) steht sie nicht in der gespeicherten Liste der Regeln des Benutzers · Test: GUI-Smoke + Unit
- **AC-M6-46-3** (#107, B4) – *Gegeben* die Quelle enthält das Repository eines anderen lokalen Kestic-Ziels, *wenn* die Quelle gewählt, das Backup gespeichert oder die Backup-Seite gezeigt wird, *dann* (a) erscheint eine Warnung mit dem Ziel und `[Ausschliessen]`, und (b) fügt `[Ausschliessen]` die Regel mit einem Klick hinzu · Test: GUI-Smoke + Unit
- **AC-M6-46-4** (#107, B4) – *Gegeben* Pfade mit symbolischen Links bzw. `..`, *wenn* geprüft wird, ob die Quelle ein Repository enthält, *dann* (a) vergleicht Kestic die aufgelösten Pfade mit denselben Grenzen wie die Prüfung beim Wiederherstellen, und (b) prüft es Netzwerkziele nicht · Test: Unit (Tabelle mit Temp-Ordnern und Links)

## Optionen für restic-Kenner (#107, B13 (i) und (ii)) (M6-S47)

- **AC-M6-47-1** (#107, B13 (i)) – *Gegeben* die Quelle eines Backups, *wenn* «Nur dieses Dateisystem» gesetzt ist, *dann* (a) enthält der Aufruf `--one-file-system`, (b) zeigt «Befehl anzeigen» die Option, und (c) ist die Option bei einem Backup aus dem Onboarding-Assistenten gesetzt (AC-M6-01-2 (e)), und (d) bleibt sie bei bestehenden Backups aus (keine Migration setzt sie) · Test: Unit (Aufruf) + Integration + GUI-Smoke
- **AC-M6-47-2** (#107, B13 (i)) – *Gegeben* Einhängepunkte unterhalb der Quelle (Fixture von `/proc/self/mountinfo`), *wenn* die Vorschau (Dry-Run) gezeigt wird, *dann* (a) listet sie diese Einhängepunkte, und (b) sagt sie je Punkt, ob er gesichert wird (abhängig von «Nur dieses Dateisystem») · Test: Unit (Fixture) + GUI-Smoke
- **AC-M6-47-3** (#107, B13 (ii)) – *Gegeben* «Pfad testen» in den Ausschluss-Regeln, *wenn* das Ergebnis erscheint, *dann* (a) nennt es die Optionen, die es nicht prüft (Marker-Dateien, `--exclude-caches`, Grössenregel), sofern sie für das Backup gesetzt sind · Test: GUI-Smoke + Unit
- **AC-M6-47c-1** (#355) – *Gegeben* ein Probelauf-Ergebnis mit einem Einhängepunkt unterhalb der Quelle, *wenn* der Zustand abgeleitet wird, *dann* gilt (a) Einträge unterhalb (oder der leere Einhängepunkt selbst) → «Wird gesichert», (b) anderes Dateisystem bei «Nur dieses Dateisystem» (auch wenn zusätzlich ausgeschlossen) → «Wird nicht gesichert (nur dieses Dateisystem)», (c) keine Einträge bei ausgeschalteter Option oder Ausschluss über Marker-Datei (`CACHEDIR.TAG` / `--exclude-if-present`) → «Wird nicht gesichert (ausgeschlossen)» · Test: Unit
- **AC-M6-47c-2** (#355) – *Gegeben* ein echtes Temp-Repo und eine Quelle mit ausgeschlossenem Unterordner, *wenn* der Probelauf läuft, *dann* (a) fehlt ein Pfad unterhalb des ausgeschlossenen Ordners in `files` und der Einhängepunkt gilt als ausgeschlossen, (b) gilt ein leerer, nicht ausgeschlossener Einhängepunkt als gesichert, und (c) gelten Einhängepunkte mit `CACHEDIR.TAG` bzw. `--exclude-if-present` als ausgeschlossen, wobei `--one-file-system` Vorrang vor Ausschluss hat · Test: Integration (restic 0.18.0 und aktuell)
- **AC-M6-47c-3** (#355) – *Gegeben* die Vorschau mit einem Einhängepunkt unterhalb eines ausgeschlossenen Ordners (festes `mountinfo`), *wenn* sie angezeigt wird, *dann* (a) zeigt die Zeile «Wird nicht gesichert (ausgeschlossen)» · Test: GUI-Smoke (Screenshot)

## «Nur dieses Dateisystem» als Vorgabe für neue Backups (#353) (M6-S47b)

- **AC-M6-47b-1** (#353) – *Gegeben* ein neues Backup aus dem Onboarding oder «Neues Backup», *wenn* es gespeichert wird, *dann* (a) ist `one_file_system` gesetzt (sofern im Assistenten nicht abgeschaltet), und (b) enthält sein Backup-Aufruf `--one-file-system` · Test: Integration
- **AC-M6-47b-2** (#353) – *Gegeben* eine vor dieser Änderung gespeicherte Konfiguration ohne das Feld, *wenn* sie geladen wird, *dann* (a) bleibt die Option aus · Test: Unit
- **AC-M6-47b-3** (#353) – *Gegeben* eine Quelle mit einem Einhängepunkt darunter, *wenn* die Zusammenfassung des Assistenten erscheint, *dann* (a) nennt sie diesen Einhängepunkt als nicht gesichert, und (b) ohne Einhängepunkt darunter gibt es keine solche Zeile · Test: GUI-Smoke (feste mountinfo)
- **AC-M6-47b-4** (#353) – *Gegeben* ein Backup mit eingeschalteter Option, *wenn* der Benutzer sie unter «Vorlagen» abschaltet und speichert, *dann* (a) hat der nächste Aufruf kein `--one-file-system` · Test: Integration

## «Befehl anzeigen» für jede Aktion (#107, B16) (M6-S49)

- **AC-M6-49-1** (FR-34, #107, B16) – *Gegeben* jede Aktion, die restic aufruft, darunter `forget` nach dem Backup und in der Vorschau der Aufbewahrung, `prune` und `check` und die Vorschau der Wartung, `restore` und seine Vorschau, das ⋮-Menü eines Ziels und die Zusammenfassungen der Assistenten, *wenn* der Benutzer «Befehl anzeigen» wählt, *dann* (a) gibt es die Aktion dort, und (b) zeigt sie den Aufruf, wie Kestic ihn startet · Test: GUI-Smoke + D-Bus
- **AC-M6-49-2** (FR-34, #107, B16) – *Gegeben* die Arten von restic-Aufrufen in `core`, *wenn* sie mit den Stellen verglichen werden, die «Befehl anzeigen» anbieten, *dann* (a) hat jede Art mindestens eine Stelle · Test: Unit
- **AC-M6-49-3** (FR-34, NFR-02, #107, B16) – *Gegeben* ein angezeigter Befehl, *wenn* er nach Secrets durchsucht wird, *dann* (a) enthält er kein Passwort und keine Zugangsdaten, und (b) steht jede Backend-Variable entweder als `NAME="$(kestic secret get <ziel-id> <name>)"` mit einem Wert, der nicht als Secret zählt, oder als Platzhalter einer älteren Config (AC-M6-60-3) · Test: Integration

## Ergebnisse nennen Snapshots (#107, B17) (M6-S50)

- **AC-M6-50-1** (FR-18, #107, B17) – *Gegeben* ein Lauf mit Backup und Aufbewahrung, *wenn* das Lauf-Detail gezeigt wird, *dann* (a) nennt es den erstellten Snapshot (kurze ID), (b) nennt es die Snapshots, die `forget` entfernt hat, und (c) zeigt es die Startzeit je Befehl · Test: Integration + GUI-Smoke
- **AC-M6-50-2** (FR-07, #107, B17) – *Gegeben* die Seite zum Durchsuchen eines Snapshots, *wenn* sie öffnet, *dann* (a) zeigt sie den Kopf aus §8.12 (Datum, Grösse, Host, im Expertenmodus zusätzlich Snapshot-ID und Tags), und (b) steht die Dauer zwischen Grösse und Host, sofern restic sie im Snapshot führt · Test: Unit + GUI-Smoke
- **AC-M6-50-3** (FR-06, #107, B17) – *Gegeben* das Menü eines Snapshots, *wenn* «Snapshot-ID kopieren» gewählt wird, *dann* (a) steht die volle ID in der Zwischenablage · Test: GUI-Smoke
- **AC-M6-50-4** (FR-49, #107, B17) – *Gegeben* eine Gruppe verwaister Snapshots, *wenn* ihre Überschrift gezeigt wird, *dann* (a) lautet sie «Tag kestic:…» statt «ID …» · Test: GUI-Smoke

## Shell-Umgebung (#380) (M6-S60)

- **AC-M6-60-1** (FR-34, NFR-02) – *Gegeben* ein REST-Ziel mit Anmeldung und ein S3-Ziel, beide mit gespeicherten Zugangsdaten, *wenn* der angezeigte Befehl von `init` und von `snapshots` unverändert in `bash` läuft, *dann* (a) legt `init` das Repository an, (b) listet `snapshots` die Snapshots, und (c) enthält keiner der beiden Befehle ein Passwort oder Zugangsdaten · Test: Integration (restic 0.18.0 und aktuell)
- **AC-M6-60-2** (FR-34, NFR-02) – *Gegeben* ein Ziel, *wenn* im ⋮-Menü des Ziel-Details «Shell-Umgebung kopieren» gewählt wird, *dann* (a) steht in der Zwischenablage nach der Kommentarzeile aus (d) eine Zeile `unset` für die exportierten Variablen mit den Präfixen, die Kestic vor dem Start von restic für irgendeine Ziel-Art oder für Abläufe, die Keys im Repo ändern, leert (auch `RESTIC_FROM_`), und für die Variablen, die Kestic immer entfernt (`RESTIC_PASSWORD`, `RESTIC_PASSWORD_FILE`, `RESTIC_REPOSITORY_FILE`, `RESTIC_TLS_CLIENT_CERT`, `RESTIC_CACERT`, dazu `RESTIC_KEY_HINT`), ohne gleichnamige Shell-Funktionen zu entfernen, danach je eine Zeile `export` für `RESTIC_REPOSITORY`, `RESTIC_PASSWORD_COMMAND` und jede Backend-Variable, in derselben Form wie im angezeigten Befehl, sodass nach den Zeilen eines Ziels A und danach eines Ziels B keine Variable von A mit einem Präfix oder Namen, den Kestic leert, gesetzt bleibt, gleich welcher Art A und B sind (frei benannte Variablen eines generischen Ziels ausserhalb dieser Präfixe bleiben gesetzt; dafür steht (d)), (b) listet `restic snapshots` in einer Shell mit diesen Zeilen die Snapshots eines REST- und eines S3-Ziels, (c) enthält der Text kein Passwort und keine Zugangsdaten, und (d) ist die erste Zeile ein übersetzter Kommentar, dass der Text für eine eigene, neue Terminal-Sitzung gedacht ist · Test: Integration (restic 0.18.0 und aktuell) + GUI-Smoke
- **AC-M6-60-3** (NFR-02) – *Gegeben* die Backend-Variablen eines Ziels, *wenn* Befehl oder Shell-Umgebung sie zeigen, *dann* (a) steht jede Variable mit Wert im Passwortspeicher als `NAME="$(kestic secret get <ziel-id> <name>)"`, (b) steht ein Wert aus der Config im Klartext (Region, Benutzername, Variablen ohne «Geheim»), und (c) steht ein Wert aus der Config als `<value>`, wenn der Name der Variable `KEY`, `SECRET`, `TOKEN`, `PASS`, `SAS` oder `CREDENTIAL` enthält (ältere Config mit ausgeschaltetem «Geheim»); ein Passwort in der Repository-Adresse einer älteren Config steht als `<password>` · Test: Unit
- **AC-M6-60-4** (NFR-02) – *Gegeben* `kestic secret get`, *wenn* es (a) mit `--help` läuft, *dann* stehen Aufruf, Namen und Exit-Codes auf stdout, Exit 0; *wenn* (b) ein unbekannter `<name>` folgt, *dann* bleibt stdout leer, stderr nennt den Namen und den Aufruf, Exit 2; *wenn* (c) unter einem bekannten `<name>` nichts gespeichert ist, *dann* bleibt stdout leer, Exit 1 · Test: Integration + Unit

## Mehrfach-Ordnerauswahl für Ausschluss-Regeln (#549)

- **AC-M8-549-1** (FR-02, #549) – *Gegeben* die Quelle eines Backups, *wenn* «Ordner hinzufügen» in den Ausschluss-Regeln oder im Backup-Assistenten geöffnet wird, *dann* (a) öffnet der Dialog direkt in der Quelle (`sourcePath`, Fallback nächster vorhandener Elternordner bzw. `$HOME`) ohne oberhalb der Quelle navigieren zu können, (b) liest jeder Ordnerwechsel asynchron genau eine Ebene (`read_dir`) abseits des UI-Threads ohne Dateien oder Symlinks und ohne rekursive Traversierung, und (c) zeigt ein unlesbarer Ordner eine ruhige Meldung ohne Absturz · Test: Unit (`file_chooser::tests`) + GUI-Smoke
- **AC-M8-549-2** (FR-02, #549) – *Gegeben* besuchte Ordner im geöffneten Auswahldialog, *wenn* per Breadcrumb, Zurück-Taste oder Filter/Versteckt-Schalter gearbeitet wird, *dann* (a) bedient ein RAM-Sitzungscache bereits besuchte Ordner ohne erneuten Plattenzugriff und wird beim Schliessen geleert, und (b) verwirft ein monotoner Generationszähler veraltete Antworten · Test: Unit (`file_chooser::tests`)
- **AC-M8-549-3** (FR-02, #549) – *Gegeben* bereits ausgeschlossene Ordner oder übergeordnete Ausschluss-Regeln (einschliesslich im selben Dialog vorgemerkter übergeordneter Auswahlen), *wenn* Unterordner angezeigt werden, *dann* (a) sind diese Einträge deaktiviert mit Hinweis «Bereits ausgeschlossen» bzw. «Übergeordneter Ordner ausgeschlossen», und (b) entfernt das Vormerken eines übergeordneten Ordners bereits vorgemerkte Unterordner und das Übernehmen normalisiert und dedupliziert die gewählten Ordner mit `$HOME` gegen bestehende Regeln · Test: Unit (`file_chooser::tests`) + GUI-Smoke
- **AC-M8-549-4** (FR-02, NFR-09, #549) – *Gegeben* der Auswahldialog als bewegliches und in Breite und Höhe skalierbares modales Fenster in «Backup → Ausschluss-Regeln» oder im Backup-Assistenten, *wenn* mehrere Ordner über verschiedene Unterordner hinweg gewählt, versteckte Ordner per `Ctrl+H` umgeschaltet, das Fenster vergrössert und per Tastatur (`Tab`, `Leertaste`, `Enter`, `Backspace`/`Alt+Hoch`, `Esc`) bedient werden, *dann* (a) bleiben Auswahlen über Ordnerwechsel erhalten und die Auswahlliste wächst proportional mit dem Fenster mit, (b) übernimmt `[X Ordner ausschliessen]` alle gewählten Ordner auf einmal, und (c) kehrt der Fokus beim Schliessen zum Auslöse-Knopf zurück · Test: GUI-Smoke (breit/schmal/vergrössert, DE/EN)
