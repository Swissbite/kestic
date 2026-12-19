# restic-Integration

Besitzer aller restic-Fakten, die Kestic nutzt (E14). Geprüft am 2026-11-15 mit restic 0.19.1 gegen Temp-Repos bzw. in der [restic-Doku](https://restic.readthedocs.io/en/stable/), sofern nicht anders vermerkt.

## Folgen für Kestic

Folgen für Kestic:

- **Ausschluss-Regeln:** Globs, kein Regex; Env-Variablen nur in Exclude-Dateien → Kestic schreibt Regeln als Exclude-Datei pro Backup. Negation wirkt nicht unter ganz ausgeschlossenen Ordnern → Linter-Regel (FR-27) und Hinweis im Editor (FR-02).
- **Integration:** CLI mit `--json`, Parser tolerant (NFR-10), Exit-Codes explizit abbilden (FR-37).
- **Locks (P41):** Vorschauen (`forget`/`prune --dry-run`) mit `--no-lock`; veralteter Lock entsteht nur bei hartem Abbruch (SIGKILL, Absturz), Tests legen ihn so an. Backups pro Ziel parallel möglich, `forget`/`prune`/`check` exklusiv → Warteschlange pro Ziel ([domain-model.md](domain-model.md)).
- **Leerer Mountpoint** ergibt Exit 0 mit leerem Snapshot → Vorabprüfung (FR-29).
- **Keys:** Master-Key ändert sich nie → Wiederherstellungs-Kit als eigener, widerrufbarer Key (FR-35).
- **Backends & Releases:** Grundlage für Onboarding ([architecture.md](architecture.md)) und Download inkl. Signaturprüfung (FR-33).
- **Mindestversion 0.18.0** (Fehler als JSON, Exit-Codes 10–12, `check --json`). Ubuntu 24.04 und Derivate (inkl. TUXEDO OS, KDE neon) liefern 0.16.4 → FR-33 ist MVP.
- **Getestete Versionen:** 0.18.0 (Mindestversion) und 0.20.0 (aktuell, `RESTIC_LATEST_VERSION` in `scripts/bootstrap.sh`); `just verify` führt die Integrationstests gegen die aktuelle aus und die Tests mit versionsabhängigem Verhalten (unten: `prune`, `forget`, `tag`, Exit-Codes, `exit_error`) zusätzlich gegen 0.18.0 ([test-strategy.md](test-strategy.md) §restic-Versionen). 0.19 hat keinen eigenen Code-Pfad und wird nicht getestet.
- **Fehler älterer restic-Versionen** behebt restic, nicht Kestic. Ein Beispiel ist restic/restic#22180, behoben in 0.20.0: Ein präparierter Snapshot mit Symlink und Ordner gleichen Namens lässt `restore` ausserhalb des Ziels schreiben. Kestic fängt solche Fehler nicht ab; jede unterstützte Version ab 0.18.0 sichert und stellt wieder her, ohne Sperre, Warnung oder Download-Pflicht. Ist die verwendete Version älter als die aktuell getestete, zeigt die Einstellung «restic-Quelle» nur den Zusatz «· empfohlen: <getestete aktuelle Version>» (AC-M4-05-22).
- **Fortschritt beim Sichern:** Die Prozentzahl gilt erst, wenn restic mit der Suche fertig ist; bis dahin zeigt Kestic keine Prozentzahl (Abschnitt «Fortschritt beim Sichern»).
- **Ergebnis eines Wartungslaufs:** entfernte Snapshots aus `forget --json`, freigegebener Platz ab restic 0.20.0 aus `prune --json`, bei älteren Versionen aus der Textzeile `total prune:` (einzige Ausnahme von «nur JSON», tolerant ausgewertet), Fehlerzahl aus `check --json` (Abschnitt «Wartung»).
- **Source of Truth (E14):** Dieses Dokument ist Besitzer aller restic-Fakten, die Kestic nutzt (Exit-Codes, Ausschluss-Semantik, Versionen), jeweils mit Datum.

## Fakten

### Ausschluss-Muster

- Globs nach Go `filepath.Match` plus `**` als ganze Pfadkomponente, **kein Regex** ([040_backup](https://restic.readthedocs.io/en/stable/040_backup.html)).
- Ohne führenden `/` matcht ein Muster auf jeder Ebene: `.git` schliesst alle `.git`-Ordner aus.
- Env-Variablen werden in Exclude-**Dateien** expandiert (`os.ExpandEnv`, `$$` für ein literales `$`, `~` wird nicht expandiert), **nicht** in `--exclude` auf der Kommandozeile.
- Negation `!` schliesst wieder ein, aber **nicht unterhalb eines ganz ausgeschlossenen Ordners**: `dir` + `!dir/inner` → nichts gesichert; `dir/*` + `!dir/inner` → `inner` gesichert.
- Weitere Optionen: `--iexclude`, `--iexclude-file`, `--exclude-caches` (CACHEDIR.TAG), `--exclude-if-present <file>[:header]`, `--exclude-larger-than`, `--one-file-system`, `--skip-if-unchanged`.

### Credentials

- `RESTIC_REST_USERNAME`/`RESTIC_REST_PASSWORD` → REST-Zugang muss nicht in die Repo-URL. Für REST-Ziele entfernt Kestic geerbte Variablen, deren Name mit `RESTIC_REST_` beginnt, aus der Umgebung von restic: Benutzername und Passwort kommen nur aus dem Ziel.
- `RESTIC_PASSWORD_COMMAND` holt das Repo-Passwort aus einem beliebigen Programm (Secret-Store, Passwortmanager). Für Backend-Credentials gibt es keine `_COMMAND`-Variante.
- S3: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, optional `AWS_DEFAULT_REGION`; Repository `s3:<endpoint mit Schema>/<bucket>[/<pfad>]`, z. B. `s3:https://s3.example.com:9000/backup`. Vor dem Setzen eigener Werte entfernt Kestic jede geerbte Variable, deren Name mit `AWS_`, `RESTIC_AWS_` oder `MINIO_` beginnt (Zugangsdaten, Profil, Rolle, Region; restic liest auch die Variablen von MinIO), aus der Umgebung von restic, bei Läufen wie beim Verbindungstest: Zugangsdaten kommen nur aus dem Passwortspeicher (FR-08). Fehlt der Bucket, meldet der Verbindungstest das mit Namen («Bucket ‹name› gibt es noch nicht; Kestic legt ihn beim Anlegen des Ziels an.», Hinweis `bucket_missing`); `init` legt ihn beim Anlegen an. Der Pfad im Bucket enthält keine Leerzeichen, Anführungszeichen, `#`, `?` oder `%`: restic liest die Adresse als URL und wiederholt sie ungequotet in den Meldungen, die Kestic auswertet; das Formular weist darauf hin.
- SFTP: Repository `sftp://<benutzer>@<host>:<port>/<pfad>`; ein Schrägstrich nach dem Host heisst «relativ zum Heimordner», ein absoluter Pfad braucht zwei (`sftp://u@h:22//srv/repo`) **[angenommen, prüft M5-S01 an der restic-Doku und im Test]**. Den Port gibt restic selbst an ssh weiter. ssh-Optionen über `-o sftp.args="…"` (Kestics Werte: [architecture.md](architecture.md) «SFTP und Host-Schlüssel»).
- Kestic setzt `RESTIC_PASSWORD_COMMAND`, `RESTIC_REPOSITORY` und die Backend-Variablen selbst. Benutzer-Variablen des generischen Formulars, die damit kollidieren (`RESTIC_PASSWORD*`, `RESTIC_REPOSITORY*`, `RESTIC_KEY_HINT`) oder den Prozess umlenken (`PATH`, `HOME`, `LD_*`), weist `core` ab (AC-M5-03-7). Ein schon gespeichertes Ziel mit `RESTIC_KEY_HINT` lädt weiter; die Variable erreicht restic nie, und beim nächsten Ändern des Ziels weist `core` sie ab.
- Ebenso weist `core` Variablen ab, die das Programm hinter `RESTIC_PASSWORD_COMMAND` (`kestic secret get`) umlenken würden: `XDG_*`, `DBUS_SESSION_BUS_ADDRESS`, `GCONV_PATH` und `TMPDIR`.
- Für Ziele des generischen Formulars entfernt Kestic geerbte Variablen, deren Name mit `B2_`, `AZURE_`, `IDENTITY_`, `MSI_`, `IMDS_` (verwaltete Identität von Azure), `GOOGLE_`, `CLOUDSDK_`, `GCE_` (gcloud-Konfiguration und Metadaten-Server), `OS_`, `ST_` (Swift), `RCLONE_` oder `AWS_` (rclone liest sie für einen S3-Remote) beginnt, aus der Umgebung von restic, wie bei S3; die erfassten Variablen des Ziels setzt es danach.
- Ein `azure:`-Ziel braucht `AZURE_ACCOUNT_KEY`, `AZURE_ACCOUNT_SAS` oder `AZURE_FORCE_CLI_CREDENTIAL=true` (ausdrücklich die Anmeldung der Azure-CLI des Benutzers), ein `gs:`-Ziel `GOOGLE_ACCESS_TOKEN` oder `GOOGLE_APPLICATION_CREDENTIALS`, jeweils im Ziel selbst erfasst (als Wert oder geheim). Sonst sucht restic selbst nach Zugangsdaten (verwaltete Identität, Azure-CLI, gcloud-Anmeldung, Metadaten-Server). Ohne eine davon weisen Formular, `AddDestination` und `UpdateDestination` das Ziel ab; Verbindungstest (`credentials_not_entered`) und Lauf enden mit derselben Meldung, die die Variablen nennt, ohne restic zu starten. Eine bestehende Config mit einem solchen Ziel lädt weiterhin (AC-M5-03-8).
- Für jedes Ziel entfernt Kestic geerbte `RESTIC_TLS_CLIENT_CERT` und `RESTIC_CACERT` (Client-Zertifikat mit Schlüssel bzw. CA-Zertifikat) aus der Umgebung von restic, wie `RESTIC_PASSWORD_FILE`; ein Ziel des generischen Formulars kann sie selbst erfassen (AC-M5-03-9).
- «Geheim» ist für eine neue Variable vorausgewählt, wenn ihr Name `KEY`, `SECRET`, `TOKEN`, `PASS` (auch `PASSWORD`), `SAS` oder `CREDENTIAL` enthält (P22).
- Eine `rclone:`-URL mit einem geheimen Parameter (Name wie bei «Geheim», ausser Dateipfaden `*_file`, z. B. `pass=`, `token=`) weist `core` ab, mit dem Hinweis, den Wert als geheime Variable zu erfassen (`secret_in_url`): die URL steht in der Config und im Befehl.

### Integration & Locks

- Code liegt unter `internal/`, keine dokumentierte Library-API. Dokumentierte Schnittstelle ist die JSON-Ausgabe (`--json`, [075_scripting](https://restic.readthedocs.io/en/stable/075_scripting.html)): rückwärtskompatibel gedacht, neue Felder/Message-Typen jederzeit möglich, `prune` erst ab 0.20.0 mit JSON (davor Textausgabe, Abschnitt «Wartung»), unbekannte Exit-Codes = Fehler.
- `backup` nimmt einen nicht-exklusiven Lock (mehrere Backups ins selbe Repo gleichzeitig möglich); `forget`, `prune`, `check` nehmen einen exklusiven und brechen bei laufendem Backup mit Exit 11 ab.
- Lock-Verhalten (geprüft 2026-11-15, restic 0.19.1): SIGTERM → restic räumt auf und gibt den Lock frei; SIGKILL → Lock bleibt liegen, `restic unlock` entfernt ihn (Prozess auf demselben Host läuft nicht mehr). Ein so liegengebliebener **exklusiver** Lock (z. B. von `check`) blockiert danach `backup` und `forget` mit Exit 11, bis `unlock` läuft. Die Lock-Datei enthält System-Hostname, Benutzer, PID und `exclusive`; `RESTIC_HOST`/`--host` ändern nur den Snapshot-Host, nicht den Lock.
- `forget --dry-run` und `prune --dry-run` nehmen ebenfalls einen Lock und scheitern während eines Backups mit Exit 11; mit `--no-lock` laufen sie. `restore --dry-run` läuft während eines Backups.
- `restore` auf einem nur lesbaren Ziel (`read_only = true`) übergibt `--no-lock`, weil ein schreibgeschütztes Repository keine Lock-Datei anlegen kann; auf beschreibbaren Zielen bleibt der nicht-exklusive Lock erhalten.

### Exit-Codes & fehlende Quellen

- 0 ok, 1 Fehler, 3 unvollständig, 10 Repo fehlt, 11 Lock, 12 falsches Passwort (Versionen siehe Abschnitt «Versionen»).
- Eine von mehreren Quellen fehlt → Snapshot wird erstellt, Exit 3. Alle fehlen → Exit 1, kein Snapshot.
- **Falle:** leeres Verzeichnis, z. B. nicht gemounteter Mountpoint → Exit 0, Snapshot mit 0 B. Vor dem Backup selbst prüfen.

### Hostname, Gruppierung & Tags

- Jeder Snapshot speichert den Hostnamen (`--host` überschreibt, Default `$RESTIC_HOST` bzw. System-Hostname).
- `backup` (Parent-Suche) und `forget` gruppieren per Default nach `host,paths`. Nach einem Hostname-Wechsel: `no parent snapshot found, will read all files` (vollständiges Neueinlesen) und `forget` bildet getrennte Gruppen → alte Snapshots werden nie mehr bereinigt.
- `forget` gruppiert per Default **nicht** nach Tags.
- Robustes Muster: pro Snapshot-Reihe ein eindeutiger Tag und `--group-by tags` für `backup` und `forget`.
- `tag --remove <alt> --add <neu> <ids>` ändert die Tags in einem Aufruf; jeder geänderte Snapshot erhält eine neue ID, die alte steht im Feld `original`. Ohne Snapshot-IDs ändert `tag` **alle** Snapshots des Repos: Kestic ruft es nie ohne IDs auf. `tag` nimmt den exklusiven Lock. Fehlt eine genannte ID (inzwischen per `forget` entfernt), überspringt restic 0.18 sie mit Exit-Code 0, restic 0.20 bricht ab und ändert nichts; Kestic listet die Snapshots deshalb direkt vor `tag` neu und wiederholt einen fehlgeschlagenen Aufruf mit den noch vorhandenen IDs, solange welche verschwunden sind. `--group-by tags` gruppiert nach dem ganzen Tag-Satz: ein umgetaggter Snapshot mit weiteren Tags bildet eine eigene Gruppe.
- `dump --no-lock <snapshot-id> /kestic-meta.json` liest das Dokument eines Metadaten-Snapshots (FR-49).

### Repo-Identität und Umzug

_Geprüft 2026-11-15, restic 0.19.1._

- Jedes Repo hat eine eindeutige **Repo-ID** (`restic cat config`, Feld `id`).
- Wird das Repo-Verzeichnis kopiert oder ist es unter neuer URL bzw. neuem Pfad erreichbar (z. B. `rsync` auf neue Disk, NAS mit neuer IP), bleiben **Repo-ID und Snapshot-IDs gleich**.
- `restic copy` in ein neues Repo: **neue Repo-ID und neue Snapshot-IDs**; Tags bleiben erhalten, jeder kopierte Snapshot trägt im Feld `original` die ID des Quell-Snapshots. Ein folgendes `backup` mit `--group-by tags` findet dort seinen Parent. Die Keys sind die des Ziel-Repos, alte Passwörter bzw. Recovery-Keys gelten dort nicht.
- Mehrfaches `copy` (A → B → C): `original` in C zeigt weiterhin auf den Snapshot in A (restic überschreibt ein gesetztes `original` nicht). Snapshots, die nie kopiert wurden, haben kein `original`; für Abgleiche daher «`original`, sonst `id`» verwenden.

### Aufbewahrung (`forget`)

- `--keep-last/-hourly/-daily/-weekly/-monthly/-yearly n` (je auch `unlimited`), `--keep-within <dauer>`, `--keep-within-hourly/-daily/-weekly/-monthly/-yearly <dauer>` (z. B. `1y5m7d2h`), `--keep-tag`.
- Zeiträume zählen **ab dem neuesten Snapshot**, nicht ab jetzt.
- `--keep-daily 7` = die 7 jüngsten Tage **mit Snapshots** (bei Lücken weiter zurück); `--keep-within-daily 7d` = je einer pro Tag der letzten 7 Kalendertage.
- Regeln gelten pro Gruppe und sind kombinierbar; reichen die Snapshots für eine Zeitraum-Regel nicht, bleibt der älteste erhalten.
- `forget --dry-run` zeigt pro Snapshot die Gründe («Reasons»). `--unsafe-allow-remove-all` erlaubt das Löschen aller Snapshots einer Gruppe.

### Keys & Master-Key

- Ein Repo kann mehrere Keys haben (`key add/list/passwd/remove`); jeder schützt denselben **Master-Key**, der sich nie ändert ([design.rst](https://github.com/restic/restic/blob/master/doc/design.rst)).
- Test: Zusatz-Key anlegen → Passwort des Haupt-Keys ändern → Zusatz-Key öffnet das Repo weiterhin, altes Passwort liefert Exit 12, Master-Key identisch.
- **Folge:** Ein Passwortwechsel sperrt niemanden aus, der den Master-Key schon hatte; das geht nur mit neuem Repo + `copy`. Ein separater, widerrufbarer Recovery-Key ist darum nicht unsicherer als ein Kit, das ans Passwort gebunden ist.

### Backends

- Nativ: Local, SFTP (braucht `ssh`), REST-Server, S3 und kompatible, Swift, B2, Azure, GCS. rclone braucht das `rclone`-Binary.
- Doku-Reihenfolge: Local, SFTP, REST, S3, MinIO, S3-kompatibel, Wasabi, Alibaba OSS, Swift, B2, Azure, GCS, rclone ([030_preparing_a_new_repo](https://restic.readthedocs.io/en/stable/030_preparing_a_new_repo.html)).
- Doku rät von Repos auf CIFS/SMB-Freigaben ab (Kompatibilitätsprobleme älterer Kernel).

### Releases & Verifikation

- Release-Assets: `restic_<v>_linux_amd64.bz2`, `restic_<v>_linux_arm64.bz2`, `SHA256SUMS`, `SHA256SUMS.asc`.
- Signatur-Key-Fingerprint: `CF8F 18F2 8445 7597 3F79 D4E1 91A6 868B D3F7 A907` ([020_installation](https://restic.readthedocs.io/en/stable/020_installation.html)).
- `self-update` nur bei offiziellen Release-Builds. Kestic nutzt es nicht: Updates des App-verwalteten restic laufen über denselben Download wie die Erstinstallation, damit es einen Vertrauensanker und einen testbaren Weg gibt ([architecture.md](architecture.md) «restic-Bereitstellung»).
- **[verifiziert: 2026-11-23, restic 0.20.0, gpgv 2.4.8]** `releases/latest` der GitHub-API nennt nur veröffentlichte Releases ohne Entwürfe und Vorabversionen (GitHub-Dokumentation «Get the latest release»; die Antwort für v0.20.0 trug `draft: false` und `prerelease: false`). Asset-Downloads leiten weiter: `github.com/restic/restic/releases/download/v0.20.0/SHA256SUMS` antwortet mit `302` auf `release-assets.githubusercontent.com`. `gpgv --keyring <Export des Schlüssels> --status-fd 1 SHA256SUMS.asc SHA256SUMS` meldet `[GNUPG:] VALIDSIG CF8F18F2844575973F79D4E191A6868BD3F7A907 2026-11-19 … CF8F18F2844575973F79D4E191A6868BD3F7A907`; das letzte Feld ist der Fingerprint des Primärschlüssels. `SHA256SUMS` und `SHA256SUMS.asc` von 0.20.0 liegen als Fixture in `core/tests/fixtures/m5/`.

### Fortschritt beim Sichern (`backup --json`)

_Geprüft 2026-11-20 im Quellcode von restic 0.18.0 und 0.19.1 (`internal/ui/backup/progress.go`, `json.go`; Logik in beiden Versionen gleich) und an einem echten inkrementellen Lauf (0.19.1, 28 s, rund 288 GB, 166 000 Dateien)._

- restic sucht die Dateien und sichert gleichzeitig. `total_files` und `total_bytes` der `status`-Zeilen wachsen, bis die Suche fertig ist. `percent_done` ist `bytes_done / total_bytes` und kann deshalb fallen (beobachtet: 100 % → 88,6 % → 100 %).
- `seconds_remaining` setzt restic erst, wenn die Suche fertig ist, und nur bei einer Rate über 1 KiB/s. Der Wert ist eine ganze Zahl und fehlt bei 0 (`omitempty`). Fehlt er, läuft also die Suche, oder es bleibt weniger als 1 s, oder die Rate ist zu klein. Im beobachteten Lauf war die Suche nach 25 s fertig, `seconds_remaining` kam trotzdem nie.
- Ein eigenes Signal «Suche fertig» (`verbose_status` mit `action: scan_finished`) gibt es nur mit `-vv`. Dann schreibt restic eine Zeile pro Datei, auch für unveränderte.
- `data_added` steht nur in `summary`, nicht in `status`.

Folgen für Kestic:

- Ein Lauf ist in der Phase `scanning`, bis die erste `status`-Zeile mit `seconds_remaining > 0` kommt. Danach ist er bis zum Ende in `scan_finished`; ein späteres Fehlen von `seconds_remaining` schaltet nicht zurück.
- In `scanning` zeigt Kestic keine Prozentzahl, sondern die durchgesehene Menge (`bytes_done`, `files_done`).
- In `scan_finished` zeigt Kestic `percent_done`, nie kleiner als der zuletzt gezeigte Wert, und die Restzeit aus `seconds_remaining`, wenn vorhanden.
- Endet ein Lauf, bevor `seconds_remaining` kommt (häufig bei schnellen inkrementellen Läufen), bleibt er bis zum Ende in `scanning`. Die neu geschriebene Menge steht nach dem Lauf aus `summary.data_added` auf der Karte.
- Backup-Läufe laufen ohne `-vv` (zu viel Ausgabe); `-vv` nur für den Dry-Run. Der Restore läuft mit `-vv`, um die wiederhergestellten Dateien zu zählen.

### Wartung (`forget`, `prune`, `check`)

_Geprüft 2026-11-21 mit restic 0.18.0 und 0.19.1 an echten Temp-Repos; Ausgaben als Fixtures in `core/tests/fixtures/` (`forget_remove_two_restic_*.json`, `prune_restic_*.txt`, `check_summary_restic_*.json`). `prune --json` geprüft 2026-11-22 mit restic 0.20.0 an echten Temp-Repos (mit und ohne Umpacken), Fixture `prune_restic_0.20.0.json`._ _`forget <id…>` geprüft 2026-11-27 mit restic 0.18.0 und 0.20.0 an echten Temp-Repos (M6-S17)._

- `forget --json` schreibt eine Zeile mit einem JSON-Array von Gruppen; jede Gruppe hat `keep`, `remove` (Snapshots, sonst `null`) und `reasons`. Einen freigegebenen Platz nennt `forget` nicht. Passt kein Snapshot zum Filter, schreibt `forget --dry-run --json` nichts (keine Zeile `[]`) und endet mit Exit 0.
- `forget --json <id…>` (Snapshots per ID, ohne Regeln) schreibt in 0.18.0 und 0.20.0 nichts auf stdout; welche Snapshots entfernt wurden, steht nur in den übergebenen IDs.
- Filter (`--tag` u. a.) zusammen mit IDs: 0.18.0 meldet `Ignoring "filters": explicit snapshot ids are given`, ignoriert den Filter und entfernt die IDs (Exit 0); 0.20.0 bricht mit `explicit snapshot ids are given` ab (Exit 1) und entfernt nichts.
- Eine ID, die es nicht (mehr) gibt: 0.18.0 meldet `Ignoring "<id>": failed to load snapshot …`, entfernt die übrigen IDs und endet mit Exit 0; 0.20.0 endet mit Exit 1 und entfernt keine der übergebenen IDs.
- `prune` bis 0.19.x kennt kein JSON: Auch mit `--json` schreibt es dieselbe Textausgabe auf stdout. Die Zusammenfassung enthält die Zeile `total prune: <n> blobs / <Grösse>` (dazu `remaining:` und `unused size after prune:`); die Grösse ist `<n> B` oder eine Zahl mit drei Nachkommastellen und `KiB`, `MiB`, `GiB` oder `TiB` (Faktor 1024), in 0.18.0 und 0.19.1 gleich.
- `prune --json` ab 0.20.0 schreibt statt der Textausgabe eine `summary`-Zeile `{"message_type":"summary","blobs":{…},"bytes":{…},"packfiles":{…}}`. `bytes.remove_total` (= `bytes.remove` + `bytes.repack_remove`) ist die Grösse, die die Textzeile `total prune:` nennt, in Bytes; Kestic nutzt nur dieses Feld. Weitere Felder von `bytes` sind u. a. `used`, `unused`, `total`, `repack`, `remaining`, `remaining_unused`.
- `check --json` schreibt eine `summary`-Zeile: `{"message_type":"summary","num_errors":0,"broken_packs":null,"suggest_repair_index":false,"suggest_prune":false}`. Backup-Zusammenfassungen tragen ebenfalls `message_type: "summary"`, aber kein `num_errors`.

Folgen für Kestic:

- Aufbewahrung in zwei Aufrufen (Entscheid «Aufbewahrung ohne Mehrfach-Tags», AC-M6-17-1 bis -17-4): Plan `forget --tag kestic:<backup-id> --group-by tags --keep-… --dry-run --no-lock --json` (derselbe Aufruf wie die Vorschau), daraus die Entfernen-Liste ohne jeden Snapshot, dessen `kestic:`-Tags nicht genau der eigene sind, dann genau ein `forget <id…>` mit vollen IDs und ohne Filter; bei leerer Liste kein `forget`. Den Plan liest Kestic aus der JSON-Zeile vor dem Schwärzen von Secrets. Bekannte Grenze: Alle IDs stehen in einer Befehlszeile (65 Bytes je ID); ab rund 30 000 zu entfernenden Snapshots in einem Lauf startet `forget` nicht (`E2BIG`), der Lauf endet mit `Warnung` und «forget offen» und entfernt nichts.
- Entfernte Snapshots je Backup: Anzahl der IDs, die ein erfolgreiches `forget <id…>` bekommen hat (0 ohne `forget`). Hat ein anderer Rechner einen geplanten Snapshot zwischen Plan und `forget` schon entfernt, zählt 0.18.0 ihn mit (Exit 0); bei 0.20.0 scheitert `forget`, und der nächste Lauf plant neu.
- Freigegebener Platz: Ab restic 0.20.0 startet Kestic das echte `prune` sowie die Löschvorschau `forget --prune --dry-run --no-lock <id…>` mit `--json` und liest `bytes.remove_total` aus der `summary`-Zeile; unbekannte Felder werden ignoriert. Bei 0.18.x und 0.19.x bleibt es ohne `--json`, und Kestic wertet die Zeile `total prune:` tolerant aus (Nachkommastellen abgeschnitten). Die Wartungs-Vorschau (`prune --dry-run --no-lock`) bleibt in allen Versionen ohne `--json`. Fehlt das Ergebnis oder ist es nicht lesbar (andere Version, andere Einheit, fehlendes Feld), gibt es keine Zahl und keinen Fehler; der Lauf bleibt `ok`.
- Gezieltes Löschen per ID (`#385`): Vor `forget <id…>` listet Kestic unter exklusivem Lock die Snapshots erneut und bricht ab, falls eine bestätigte ID fehlt oder kein konfigurierter Backup-Snapshot ist (verhindert das unterschiedliche Verhalten von 0.18.0 Exit 0 vs. 0.20.0 Exit 1 bei fehlenden IDs). Gegen `--append-only` endet `restic 0.18.0` `forget --json` teils mit Exit 0 trotz `403 Forbidden` / `unable to remove snapshot` in der Ausgabe; Kestic prüft diese Verweigerung auch bei Exit 0 als `AppendOnly`, bevor `prune` startet.
- Prüfung: nur eine `summary`-Zeile mit `num_errors` gilt als Ergebnis von `check`.

### Snapshots lesen und wiederherstellen (`snapshots`, `ls`, `find`, `diff`, `restore`)

_Geprüft 2026-11-22 mit restic 0.18.0 und 0.19.1 an echten Temp-Repos; für 0.20.0 nur aus dem CHANGELOG abgeleitet (nicht ausgeführt, Fixtures vor der Umstellung der CI-Version neu erzeugen)._

- **Zielpfad:** `restore --target T` legt den vollen absoluten Pfad unter `T` an (`T/home/user/docs/a.txt`). Mit `<snapshot>:<ordner>` (z. B. `abc123:/home/user/docs`) landet der Inhalt flach in `T`; `--include` ist dann relativ zu diesem Ordner. `..` in Ordner und Include normalisiert restic. Ein unbekannter Ordner ist ein Fehler (JSON `exit_error`, «path … not found»).
- **Vorfahren:** Im Ordner-Modus fasst restic nichts ausserhalb von `T` an. Ohne Ordner meldet es jeden Vorfahrenordner (`/`, `/home`, …) als `restored` und setzt deren Metadaten.
- **Zielordner:** Ein fehlender Zielordner wird angelegt (auch verschachtelt); ein vorhandener, nicht leerer wird zusammengeführt.
- **Probelauf:** `restore --dry-run --json -vv` schreibt je Eintrag `{"message_type":"verbose_status","action":"restored|updated|unchanged|deleted","item":…,"size":n}` und am Ende `summary` (`total_files`, `files_restored`, `files_skipped`, `files_deleted`, `total_bytes`, `bytes_restored`, `bytes_skipped`); in 0.18.0 und 0.19.1 gleich. Ohne `-vv` fehlen die Einzelzeilen. Ordner, Symlinks und Hardlinks erscheinen mit `size` 0 und ohne Typ-Feld; `files_restored` zählt Ordner mit. `deleted` gibt es nur mit `--delete`. Der Probelauf akzeptiert `--no-lock`.
- **Aktion je Modus** (vorhandene Datei mit abweichendem Inhalt): `never` → `unchanged`; `if-changed` → `updated`; `if-newer` → `updated`, nur wenn die Datei im Snapshot jüngeren mtime hat, sonst `unchanged`; `always` → `updated`. Eine **identische** Datei ist in allen Modi `unchanged`, eine neue `restored`.
- **Folge:** Unter `never` sind «nicht überschrieben» (abweichend, bleibt) und «unverändert» (identisch) nicht unterscheidbar. Trennen geht mit einem zweiten Probelauf mit `--overwrite always`: `updated` dort und `unchanged` im ersten = «nicht überschrieben»; `unchanged` in beiden = «unverändert».
- **Include:** `--include` ist ein Glob. `*`, `?`, `[` und `\` müssen mit `\` maskiert werden. `[x].txt` unmaskiert trifft nichts und endet mit Exit 0 (`summary` ohne Zahlen); ein Muster ohne Treffer ist kein Fehler. Zeilenumbruch und führendes `-` im Namen sind unkritisch (Pfade beginnen mit `/`). Der Ordner in `<snapshot>:<ordner>` ist wörtlich, kein Glob.
- **Besitzer:** Ein Snapshot mit fremder uid lässt sich als normaler Benutzer ohne Fehler, Warnung und mit Exit 0 wiederherstellen; die Dateien gehören danach dem wiederherstellenden Benutzer. restic meldet das nicht. `--ownership-by-name` gibt es ab 0.19.0 und ist nur als root sinnvoll.
- **Hardlinks und Symlinks:** Hardlinks im Snapshot bleiben Hardlinks (nach dem Restore teilen die Namen einen Inode). `ls --json` nennt keine Link-Zahl (kein Feld `links`, 0.18.0 und 0.20.0), nur die `inode`. Eine überschriebene Zieldatei mit weiterem Hardlink ausserhalb des Ziels ersetzt restic, statt hindurchzuschreiben: der andere Name behält den alten Inhalt, die Verbindung bricht. Symlinks werden als Symlink wiederhergestellt, nicht aufgelöst. Ein Symlink im Zielordner, wo der Snapshot einen Ordner hat, wird auch mit `--overwrite never` durch einen echten Ordner ersetzt; wo der Snapshot eine Datei hat, bleibt er bei `never` und wird bei `always` ersetzt. Beides meldet der Probelauf als `restored`; durch den Link wird nie geschrieben (geprüft 2026-11-22, 0.18.0 und 0.20.0).
- **Datei über Ordner mit Inhalt:** Hat der Snapshot eine Datei, wo am Ziel ein Ordner mit Inhalt liegt, versucht restic den Ordner zu ersetzen, wo der Probelauf die Datei `restored` oder `updated` meldet: mit `always` und `if-changed` immer, mit `if-newer`, wenn die Datei im Snapshot neuer ist als der Ordner. Dann scheitert der Lauf mit Exit 1 (`remove …: directory not empty`), der Ordner und sein Inhalt bleiben, aber restic setzt Rechte und Änderungszeit der Datei auf den Ordner (aus 0700 wird z. B. 0644, sein Inhalt ist nicht mehr lesbar); bei einem Symlink im Snapshot scheitert der Lauf, und der Ordner bleibt unverändert. Meldet der Probelauf `unchanged` (`never`, `if-newer` mit älterer Datei), lässt restic den Ordner unverändert und endet mit Exit 0. Eine Datei mit weiteren Hardlinks im Snapshot scheitert in jedem Modus: restic legt den anderen Namen als Hardlink auf den Ordner an (`link …: operation not permitted`). Geprüft 2026-11-23 mit 0.18.0 und 0.20.0 (alle vier Modi; Datei, Symlink und Hardlink; ältere und neuere Datei), beide gleich.
- **Vorhandene Ordner am Ziel:** Einen Ordner des Snapshots, der am Ziel schon liegt, meldet der Probelauf in jedem Modus als `restored`; der Restore setzt Rechte und Änderungszeit des Ordners auf die aus dem Snapshot, auch mit `--overwrite never` (ein Ordner mit `0700` wird z. B. `0755`). Den Zielordner selbst lässt er stehen. Geprüft 2026-11-23 mit 0.20.0.
- **Repository unter dem Ziel:** Enthält ein Snapshot das Repository eines Ziels (z. B. ein Backup des Heimordners mit dem Repository darin) und liegt es unter dem Zielordner, schreibt ein Restore in das lebende Repository: Vergessene Snapshots kommen zurück, ein alter Lock lebt wieder auf (geprüft mit 0.20.0).
- **Namen, die kein UTF-8 sind:** restic zeigt solche Bytes in `ls` als U+FFFD; ein `--include` mit diesem Namen trifft die Datei nicht.
- **Links im Probelauf:** Ein Symlink und eine Datei mit weiteren Hardlinks meldet der Probelauf mit `always` und `if-changed` als `restored`, auch wenn am Ziel derselbe Eintrag liegt; mit `never` als `unchanged`. `ls --json` nennt kein Link-Ziel (geprüft 2026-11-23, 0.18.0).
- **`--target` als Text:** Ein Zielpfad mit Bytes, die kein UTF-8 sind, erreicht restic nur verlustbehaftet (U+FFFD); restic legt dann einen anderen Ordner an.
- **Einzelner Pfad:** `ls <snapshot> <pfad>` mit einer Datei liefert die Datei als ersten Knoten; daraus liest Kestic, ob ein einzeln gewählter Eintrag ein Ordner ist. `ls --recursive <snapshot> <ordner>` listet den ganzen Teilbaum.
- **Snapshot relativer Pfade:** `restic backup src` (relativ) speichert `paths: ["/abs/src"]`, der Baum hält aber `/src`; `<id>:/abs/src` scheitert mit «path … not found». Kestic nimmt Vorfahre und Originalort deshalb aus dem Baum, nie aus `paths`.
- **`ls --json`:** Erste Zeile `{"message_type":"snapshot","struct_type":"snapshot",…}`, dann je Eintrag `{"message_type":"node","struct_type":"node","name","type":"file|dir|symlink","path","size","mode","permissions","mtime","uid","gid","inode",…}`. `ls <snapshot> <ordner>` listet **eine Ebene** (der Ordner selbst ist der erste Knoten); **ohne Ordner-Argument listet restic den ganzen Baum rekursiv**. Ein fehlender Ordner ergibt Exit 0 ohne Knoten und ist von einem leeren nicht unterscheidbar. `ls <snapshot>:<ordner>` liefert Pfade relativ zum Ordner.
- **`find --json`:** Ein JSON-Array `[{"snapshot","hits","matches":[{path,type,size,mtime,…}]}]`; ohne Treffer `[]` und Exit 0. `--tag`, `--host`, `--path` filtern. `--tag a,b` ist UND, mehrfaches `--tag` ist ODER.
- **`diff --json A B`:** Zeilen `{"message_type":"change","path","modifier"}` und eine `statistics`-Zeile (`changed_files`, `added` und `removed` mit `files`, `dirs`, `bytes`, …). `modifier` ist `+` oder `-` oder eine Folge der Buchstaben `T`, `M`, `U` und `?`, die restic für einen Pfad kombiniert (z. B. `M?`: Inhalt geändert bei gleichen Metadaten, «Bitrot»; `TU`). `U` meldet restic nur mit `--metadata`. Ordner tragen ein abschliessendes `/`. Identische Snapshots ergeben nur `statistics` mit Nullen und Exit 0. Ein geänderter Hardlink-Partner erscheint als zusätzliches `M`.
- **`snapshots --json`:** Ein Array, **älteste zuerst**. `summary` (nur bei Snapshots, die mit ≥ 0.17 entstanden) enthält `data_added`, `data_added_packed`, `files_new`, `files_changed`, `files_unmodified`, `total_files_processed`, `total_bytes_processed`. Je Snapshot kommen `username`, `uid`, `gid`, `hostname`, `program_version` dazu. `latest` als Snapshot-ID ist mehrdeutig.

Folgen für Kestic:

- Kestic übergibt Snapshots immer mit der vollen ID, ruft `ls` immer mit Ordner-Argument auf und startet `restore` immer als `<snapshot>:<gemeinsamer Vorfahre der Auswahl>` (bei einem einzelnen gewählten Ordner am Originalort ist der Ordner sein eigener Vorfahre ohne `--include`; bei «neuer Ordner» bzw. einem gewählten Ordner ist es sein Elternordner mit maskiertem `--include=/<name>`). `--target` ist bei «neuer Ordner» bzw. einem gewählten Ordner dieser Ordner, beim Originalort der (abgebildete) Vorfahre, nie `/`. Jeder gewählte Eintrag geht als eigenes, maskiertes `--include=<muster>`-Argument.
- Jeder `restore`-Aufruf trägt `--overwrite` explizit (restic-Default ist `always`); `if-newer` entscheidet restic allein, Kestic rechnet keine mtimes.
- Die Vorschau liest `action` je Eintrag und zählt nicht über `summary.files_restored` (zählt Ordner mit). Ein leeres Ergebnis (Exit 0, keine Zahlen) ist eine Warnung, nie `ok`.
- Besitzer und Hardlinks meldet restic nicht; Kestic leitet die Hinweise selbst ab (uid des Snapshots gegen die des Benutzers; Hardlinks aus derselben `inode` mehrfach im rekursiven `ls` der Vorschau und aus `st_nlink > 1` der vorhandenen Zieldatei). Ein Eintrag, den der Probelauf als `restored` meldet, obwohl am Ziel schon etwas liegt (`lstat`), zählt als «überschrieben»; ein Symlink dort ergibt die Notiz `symlink_in_target`.
- Die Vorschau zählt nur Einträge, die im rekursiven `ls` keine Ordner sind; der Lauf selbst läuft mit `-vv` und erkennt Ordner nach dem Schreiben am Ziel. Eine leere Auswahl stellt den gemeinsamen Ordner der Snapshot-Pfade wieder her, wenn der Baum ihn hält, sonst `/`. Das rekursive `ls` der Vorschau liest nur die gewählten Einträge (`restic ls --recursive <id> <eintrag>…`), ohne Auswahl den wiederhergestellten Ordner. Die Ordner zwischen dem wiederhergestellten Ordner und einem gewählten Eintrag legt restic an und meldet sie im Probelauf. Liegt am Ziel an ihrer Stelle kein echter Ordner, unterscheidet der Probelauf die Fälle nicht, der Lauf aber schon: Einem Symlink auf einen Ordner weiter oben folgt restic und schreibt in einen anderen Ordner; einen Symlink oder eine Datei am Ordner, der einen gewählten Eintrag enthält, ersetzt es; an einer Datei, einem Symlink ins Leere oder einer Symlink-Schleife weiter oben scheitert der Lauf mit Exit 1 (bei einer Schleife schon der Probelauf); ist derselbe Ordner beides (Ordner eines gewählten Eintrags und weiter oben über einem anderen), scheitert der Lauf mitten drin und ersetzt den Symlink. Die Vorschau zählt diese Ordner nicht und weist ein Ziel ab, an dem einer davon kein echter Ordner ist (`invalid_target` mit diesem Pfad), bevor ein Probelauf läuft. Ein Symlink an einem gewählten Ordner oder darunter wird ersetzt, nie durchschrieben (wie ohne Auswahl). Geprüft 2026-11-23 mit 0.18.0 und 0.20.0. Die Notiz `nothing_selected_matches` gibt es nur, wenn der Probelauf keinen Eintrag meldet; gewählte Ordner ohne Dateien legt restic an. Ein Originalort mit Vorfahre `/` oder ausserhalb von `paths` braucht einen gewählten Ordner (`needs_user_choice`). Eine Vorschau, bei der der Snapshot eine Datei hat, wo am Ziel ein Ordner mit Inhalt liegt, weist das Ziel ab, wenn der Lauf dort scheitern würde (der Probelauf schreibt die Datei, oder sie hat weitere Hardlinks im Snapshot); es wird nichts geschrieben. Sonst zählt die Datei als «nicht überschrieben», und der Ordner bleibt unverändert. Eine Auswahl mit U+FFFD im Namen weist der Daemon mit `InvalidInput` ab, bevor restic läuft; die GUI nennt den Grund und bietet den Ordner an. Ein Ziel, dessen echter Pfad kein UTF-8 ist, weist der Daemon ab. Beide Absagen der Vorschau tragen `error_kind` `invalid_target` mit dem betroffenen Ordner. Liegt unter dem Ziel das Repository eines lokalen Ziels und reichen die gewählten Einträge (laut rekursivem `ls`) hinein, meldet die Vorschau `inside_repository` ohne Probelauf; einen Ausschluss mit `--exclude` gibt es dafür nicht. Einen am Ziel vorhandenen Ordner des Snapshots meldet die Vorschau mit der Notiz `folder_metadata_reset`.
- Die Reihenfolge der Snapshot-Liste (neueste zuerst) stellt der Daemon her. Ein fehlender Ordner in `ls` ist aus dem ersten Knoten erkennbar, nicht aus der Ausgabe allein.
- **Bekannte Grenzen des Restores** (geprüft 2026-11-24 mit 0.18.0 und 0.20.0):
  - Liegt am Ziel eine FIFO, ein Socket oder ein Gerät, wo der Snapshot eine Datei hat, bleibt restic beim Öffnen hängen und reagiert dort nicht auf SIGTERM; die Vorschau weist ein solches Ziel deshalb vor jedem Probelauf ab (`invalid_target`). Der Abbruch bleibt SIGTERM.
  - Endet der Daemon unerwartet (Absturz, `SIGKILL`), läuft ein gestarteter restic-Prozess weiter (kein `PR_SET_PDEATHSIG`, keine Prozessgruppe). Für eine spätere Lösung: `PR_SET_PDEATHSIG` löst aus, wenn der *Thread* endet, der das Kind gestartet hat, nicht der Prozess; restic muss also aus einem Thread starten, der so lange lebt wie der Lauf. `core` bleibt ohne `unsafe`.
  - Zwischen der letzten Prüfung des Ziels (direkt vor dem Start von restic) und dem Schreiben kann sich das Ziel noch ändern; das lässt sich ohne Unterstützung durch restic nicht schliessen. Direkt vor dem Start prüft Kestic ohne den Baum des Snapshots nur die gewählten Einträge erneut: einen Ordner darüber, der kein echter Ordner mehr ist, eine FIFO, einen Socket oder ein Gerät an ihrer Stelle, ein Repository oder einen Ordner von Kestic, den sie halten oder in dem sie liegen, und ein Ziel in einem Ordner von Kestic. Was nach der Vorschau unterhalb eines gewählten Ordners oder bei einem Restore des ganzen Ordners entsteht, prüft nur die Vorschau.
  - Die Prüfungen des Ziels vergleichen aufgelöste Pfade (Symlinks aufgelöst), nicht Gerät und Inode: Ein Bind-Mount oder ein zweiter Mount desselben Dateisystems unter einem anderen Pfad macht aus einem Repository oder einem Ordner von Kestic einen Ordner, den sie nicht als solchen erkennen.
  - Die Notiz `hard_links_affected` vergleicht die Inodes im Baum des Snapshots; `restic ls --json` liefert keine Gerätenummer, daher kann die Notiz bei einem Snapshot über mehrere Dateisysteme erscheinen, ohne dass Dateien verlinkt sind.
  - Die Zahlen des Laufs können von denen der Vorschau abweichen: restic meldet `restored` (nicht `updated`), wenn es einen Symlink oder einen Eintrag anderer Art ersetzt; der Lauf zählt das als neu, die Vorschau als überschrieben. Der Lauf zählt nur Dateien, die nach der Meldung am Ziel liegen (restic meldet auch eine Datei, die es nicht schreiben konnte, als `restored`).
  - Die gewählten Einträge werden zu je einem `--include`; zusammen sind höchstens 512 KiB erlaubt (darüber `InvalidInput`), damit der Aufruf unter der Grenze für Argumente bleibt.
- `diff` läuft ohne `--metadata`: Der Vergleich zeigt Inhalts- und Typänderungen (neu / geändert / entfernt). Bekannte Grenze: Snapshots, die sich nur in Rechten oder Zeiten unterscheiden, ergeben «Keine Unterschiede». Bei kombinierten Buchstaben entscheidet der aussagekräftigste (`?` vor `T` vor `M`).
- Kestic ruft für fremde und verwaiste Snapshots nur `snapshots`, `ls`, `find`, `diff` und `restore` auf, nie `tag`, `forget` oder `rewrite`.

### Versionen

| Feature | ab Version |
| --- | --- |
| Negative Excludes `!`, `diff --json` | 0.13.0 |
| Repo-Format v2 / Kompression | 0.14.0 |
| `rewrite` | 0.15.0 |
| `restore --json` | 0.16.0 |
| `RESTIC_REST_USERNAME`/`_PASSWORD` | 0.16.1 |
| `backup --skip-if-unchanged`, `restore --overwrite/--delete/--dry-run`, `ls --ncdu`, `version --json`, Exit 10 / 11 | 0.17.0 |
| Exit 12 | 0.17.1 |
| `check --json`, `tag --json`, fatale Fehler als JSON (`exit_error`) | 0.18.0 |
| Exit 3 auch für fehlende Quellpfade | 0.19.0 |
| `prune --json` | 0.20.0 |

Quellen: [CHANGELOG](https://github.com/restic/restic/blob/master/CHANGELOG.md), [Repology](https://repology.org/project/restic/versions), [Launchpad](https://launchpad.net/ubuntu/+source/restic), [packages.debian.org](https://packages.debian.org/search?keywords=restic).

| Distribution (Stand 2026-11-15) | restic |
| --- | --- |
| Ubuntu 26.10, Debian sid, Fedora 43/44, Arch, openSUSE Tumbleweed | 0.19.1 |
| Ubuntu 26.04 LTS | 0.18.1 |
| Debian 13, openSUSE Leap 15.6 (Backports) | 0.18.0 |
| Ubuntu 24.04 LTS und Derivate (Mint 22.3, KDE neon, Pop!_OS, Zorin OS 18.1, elementary OS 8.1, TUXEDO OS) | 0.16.4 |
| Debian 12 | 0.14.0 |

Debian testing («forky») hat aktuell kein restic, Debian 13 keine Backports.

### Änderungen von aussen (Shell-Weg)

Wenn das Repository über den dokumentierten Shell-Weg direkt mit `restic` verändert wird, toleriert Kestic folgende Eingriffe und reagiert beim nächsten Lesen bzw. Lauf wie beschrieben:

- **`rewrite`** (geprüft am 2026-12-02 von Hand mit restic 0.20.0 sowie im Integrationstest gegen 0.18.0 und aktuell): Umgeschriebene Snapshots kehren mit neuer ID zurück; `original` verweist auf die ersetzte ID, Tags (`kestic:<backup-id>`) und `time` bleiben erhalten, und der Metadaten-Snapshot (`kestic-meta:<backup-id>`) bleibt unverändert, sofern der Ausschlussfilter `/kestic-meta.json` nicht trifft (trifft ein Muster wie `*.json` oder `/kestic-meta.json`, schreibt restic ihn als leeren Metadaten-Snapshot ohne `/kestic-meta.json` neu). Kestic ordnet den Snapshot weiter dem Backup zu; die «gesichert»-Prüfung erkennt ihn über `original` (bei mehrfachem `rewrite` — das `original` auf die Zwischen-ID überschreibt — über den Zeitstempel innerhalb des ±2-Minuten-Lauffensters, wobei ein anderer umgeschriebener/umgetaggter Snapshot desselben Backups im selben Zeitfenster ebenfalls zählt) weiterhin als vorhanden, und nachfolgende `backup`- sowie `forget`-Läufe (`--group-by tags`) laufen normal weiter.
- **`tag`**: Jede tatsächliche Änderung von Tags erzeugt einen neuen Snapshot mit gesetztem `original` (ein bereits gesetztes `original` bleibt erhalten; ein Aufruf ohne Änderung lässt die ID unverändert) und gleicher `time`.
  - **Fremde Tags hinzugefügt oder entfernt:** Bleibt `kestic:<backup-id>` der einzige `kestic:`-Tag, bleibt der Snapshot dem Backup zugeordnet und als vorhanden erkannt; weil `--group-by tags` nach dem gesamten Tag-Satz gruppiert, bildet ein Snapshot mit zusätzlichem Tag bei `backup` und `forget` jedoch eine eigene Gruppe.
  - **`kestic:<backup-id>` entfernt oder zweiter anderer `kestic:`-Tag hinzugefügt:** Der Snapshot verliert die eindeutige Zuordnung und erscheint unter «nicht zugeordnet» (`unassigned`). Wird `kestic:<backup-id>` durch genau einen anderen, nicht konfigurierten `kestic:`-Tag ersetzt, erscheint er unter «verwaist» (bzw. «übernehmbar», falls ein passender `kestic-meta:`-Snapshot vorliegt). War es der Snapshot des letzten Erfolgs, markiert die nächste Snapshot-Liste ihn als fehlend (`last_snapshot_missing`). Ein leeres `kestic:`-Tag behält die Zuordnung, verhindert aber das Löschen durch die Aufbewahrung; ein zusätzliches `kestic-meta:<id>` behandelt ihn als Metadaten-Snapshot.
  - **`kestic:<backup-id>` hinzugefügt:** Ein zuvor ungetaggter Snapshot wird dem entsprechenden Backup zugeordnet, sofern er keinen weiteren `kestic:`-Tag trägt.
- **`key add` / `key remove`**:
  - Ein von aussen hinzugefügter oder entfernter fremder Key lässt Kestics gespeichertes Passwort unberührt; alle Aktionen (`snapshots`, `backup` usw.) laufen weiter. Wird der Key eines hinterlegten Wiederherstellungs-Kits von aussen entfernt, behält die Config die Kit-Markierung (`KitHint::HasKit`), bis ein neues Kit angelegt wird (bei der Ablösung gilt der fehlende Key als nicht mehr vorhanden); ein eigener Metadaten-Lauf wird dadurch nicht ausgelöst, und beim nächsten Metadaten-Snapshot steht `recovery_key_id: null`.
  - Wird **Kestics eigener Key** von aussen entfernt, scheitert der nächste Zugriff auf das Repository mit Exit 12 (`WrongPassword` bei Snapshot-Listen und Läufen); ein Backup-Lauf setzt zudem `password_rejected` am Ziel, worauf die Oberfläche «Gespeichertes Passwort aktualisieren…» anbietet, um ein verbleibendes Passwort in Kestic zu hinterlegen.
- **`forget`**: Entfernt `restic forget` von aussen den Snapshot des letzten erfolgreichen Laufs, erkennt die nächste Snapshot-Liste ihn als fehlend (`AC-M6-42-1` (d)–(g); Gesamtstatus wird `Warnung`, der Zeitplaner holt beim nächsten Tick auf, ausser bei «nur manuell»).

## Fehlerabbildung (FR-37)

Gerüst; wächst je Meilenstein, vollständig in M6-S11. Unbekannte Exit-Codes gelten als Fehler (NFR-10).

| Fall | Status | Text (DE) | Text (EN) | Handlungsoption |
| --- | --- | --- | --- | --- |
| Exit 0 | `ok` | – | – | – |
| Exit 1 (allgemein) | `Fehler` | «Backup-Befehl fehlgeschlagen» | «Backup command failed» | – |
| Exit 1 (DNS-Fehler) | `Fehler` | «Name des Ziels nicht gefunden (DNS)» | «Destination name not found (DNS)» | – |
| Exit 1 (Auth-Fehler am Backend) | `Fehler` | «Anmeldung am Ziel fehlgeschlagen» | «Login to the destination failed» | – |
| Exit 1 (Ziel nicht erreichbar) | `Fehler` | «Ziel nicht erreichbar» | «Destination unreachable» | – |
| Timeout (`not_responding`) | `Fehler` | «Der Server antwortet nicht. Prüfen Sie die Adresse und testen Sie erneut.» | «The server does not respond. Check the address and test again.» | – |
| Exit 3 | `Warnung` | «Gesichert – bis auf einige Dateien, die Kestic nicht lesen durfte.» | «Backed up – except some files that Kestic could not read.» | «Zu Ausschluss-Regeln hinzufügen…» (F4) |
| Exit 10 | `Fehler` | «Repository fehlt» | «Repository is missing» | – (in «Verbindung bearbeiten» lässt sich bei fehlendem Repo neu initialisieren) |
| Exit 11 | M1: `Fehler`; ab M3: vorübergehend → `ausstehend` + Backoff (`backup`) bzw. `Warnung` + «forget offen» (`forget`) (P2, F2) | «Repository ist gesperrt» | «Repository is locked» | «Sperre aufheben…» (`unlock_repository`, FR-19, P16) |
| Exit 12 | `Fehler` (dauerhaft, sofort Alert, F2) | «Gespeichertes Passwort stimmt nicht überein» | «Saved password does not match» | «Gespeichertes Passwort aktualisieren…» ersetzt «Jetzt sichern»; «Trotzdem jetzt sichern» im ⋮-Menü |
| unbekannter Code n | `Fehler` | «Unbekannter Fehler (Code %1)» + Rohmeldung (P6) | «Unknown error (code %1)» + raw detail (P6) | – |
| JSON `exit_error` (ab 0.18.0) | wie Exit-Code | Meldung aus `exit_error` (nach Fall eingeteilt) | Message from `exit_error` (classified per case) | je Fall |
| SFTP: `Host key verification failed` | `Fehler` (dauerhaft, F2) | «Unbekannter Server» bzw. «Der Server meldet sich anders als bisher» (AC-M5-01-4, AC-M5-01-7) | «Unknown server» / «The server identifies itself differently than before» | Verbindung testen; bei geändertem Schlüssel «Schlüssel neu bestätigen…», wenn der alte Eintrag nur in Kestics eigener Datei steht (AC-M6-62-5), sonst – |
| SFTP: `Permission denied (publickey…)` | `Fehler` (dauerhaft, F2) | «Der Server hat die Anmeldung mit Ihrem SSH-Schlüssel abgelehnt. Kopieren Sie Ihren öffentlichen Schlüssel mit ssh-copy-id auf den Server oder laden Sie den Schlüssel in den ssh-agent. Testen Sie danach erneut.» | «The server rejected the login with your SSH key. Copy your public key to the server with ssh-copy-id, or load the key into the ssh-agent. Then test again.» | – (Hinweis auf `ssh-copy-id` und ssh-agent) |
| restic zu alt / nicht gefunden | blockierend | «restic %1 ist zu alt; Kestic benötigt mindestens %2» bzw. «restic nicht gefunden; mindestens %1 erforderlich» (FR-33, P31) | «restic %1 is too old; Kestic needs at least %2» / «restic not found; at least %1 required» | Einstellung «restic-Quelle» (`check_restic_source`) |
| Passwortspeicher gesperrt | blockierend | «Der Passwortspeicher (KWallet) ist gesperrt. Kestic kann nicht auf die Ziele zugreifen.» (AC-M6-11-3) | «The password store (KWallet) is locked. Kestic cannot access the destinations.» (AC-M6-11-3) | «Entsperren…» löst die Entsperr-Abfrage des Secret Service aus; danach läuft die Aktion ohne Neustart weiter |
| Zertifikat des Servers nicht vertrauenswürdig (`x509: certificate signed by unknown authority`) | `Fehler` | «Dem Zertifikat des Servers wird nicht vertraut. Installieren Sie die Zertifizierungsstelle des Servers im System.» (AC-M6-11-4) | «The server’s certificate is not trusted. Install the server’s certificate authority in the system.» (AC-M6-11-4) | Hilfe-Aktion («Hilfe» → Handbuchkapitel «Eigener Server mit eigenem Zertifikat», AC-M6-13-5 (c)) |
| Ziel erlaubt nur Anhängen (Append-only: `forget`/`prune` mit HTTP 403 / Verweigerung) | `Warnung` | «Das Ziel erlaubt nur Anhängen. Die Aufbewahrung kann hier keine alten Snapshots entfernen.» (`append_only`) | «The destination only allows appending. Retention cannot remove old snapshots here.» (`append_only`) | – |
| Snapshot fehlt im Ziel (`no matching ID found` / `failed to load snapshot …`) | `Fehler` | «Der Snapshot existiert am Ziel nicht mehr» (`snapshot_missing`) | «The snapshot no longer exists at the destination» (`snapshot_missing`) | – |

Texte DE/EN und alle weiteren Fälle (DNS, Auth am Backend, Timeout) ergänzt die jeweilige Story; Abschluss M6-S11.

## Schreibgeschütztes Einhängen (`restic mount`, #552)

- **Aufruf:** `restic mount <mount_point>` mit Standard-Shared-Lock (kein `--no-lock`, ausser `--no-lock` bei `read_only = true`), Passwort über `RESTIC_PASSWORD_COMMAND` bzw. geschützte Backend-Umgebung (NFR-02).
- **Einhängepunkt:** Benutzerprivates Verzeichnis `$XDG_RUNTIME_DIR/kestic/mounts/<dest-id>` mit Rechten `0700` (ohne `/tmp`-Rückfall).
- **Aushängen:** `SIGINT`/`SIGTERM` an `restic mount` mit `fusermount -u`-Rückfall (und `-uz` beim Daemon-Ende); anschliessend wird das leere Verzeichnis entfernt (auch beim Daemon-Ende / Abmelden sowie für verwaiste leere Verzeichnisse beim Daemon-Start).
