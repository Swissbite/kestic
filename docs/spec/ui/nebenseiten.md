# GUI Nebenseiten

Teil von [index.md](index.md) (§8). Verbindlichkeit, Referenz-Datensatz (§0.2) und Notation (§0.3): [index.md](index.md). Bilder sind Mockups, nicht normativ. Unterseiten zeigen den Breadcrumb statt eines Titels (§4.1).

## 8. Detail- und Nebenseiten

### 8.1 Wartung bearbeiten (FR-45, FR-11, F11, P10, P15)

![maintenance light](assets/kestic-maintenance-light.png)

Aufbau, Breadcrumb «Ziele › NAS › Wartung», Aktion `[Speichern]`:
- Abschnitt **Aufräumen** (entfernt nicht mehr benötigte Daten): Häufigkeit `[Wöchentlich ▾]` · Tag `[Sonntag ▾]` · um `[12:00]`.
- Abschnitt **Prüfen** (kontrolliert die Integrität): Häufigkeit `[Monatlich ▾]` · am `[ersten Sonntag ▾]` · um `[12:00]`.
- Hinweis «Wartung läuft nur am Strom, ohne getaktete Verbindung und wenn kein Backup auf diesem Ziel läuft.»

Regeln:
- Defaults P15. **Bestätigung** (P10): beim Aktivieren oder Ändern des Aufräum-Zeitplans einmalig `PromptDialog` «Beim Aufräumen werden Snapshots, die keine Aufbewahrungsregel mehr behält, endgültig entfernt.» mit Vorschau-Zusammenfassung je Backup («Persönlicher Ordner: 3 Snapshots»).
- Gleicher Dialog bei «Wartung jetzt ausführen…».

### 8.2 Wiederherstellungs-Kit (FR-35, F8, P25–P26)

![kit light](assets/kestic-kit-light.png)

Seite «Wiederherstellungs-Kit»: Statuszeile «Kit vorhanden · erzeugt am 01.11.2026 · Key-ID 4f2a9c…»; Erklärung «Mit dem Kit lassen sich die Daten auch ohne dieses Gerät und ohne das Alltags-Passwort lesen. Kestic speichert die Kit-Passphrase nicht.»; `[Kit erneuern…]` mit «Erzeugt ein neues Kit; das bisherige wird danach ungültig.»

- Ohne Kit: `PlaceholderMessage` «Kein Wiederherstellungs-Kit» + `[Kit erzeugen…]`.
- «Kit erzeugen/erneuern» braucht Zugriff auf das Repo (`key add`): deaktiviert mit sichtbarem Grund, wenn das Ziel nicht erreichbar ist («Zuerst Ziel erreichbar machen»), der Passwortspeicher gesperrt ist (§6.1, «Zuerst Passwortspeicher entsperren») oder das gespeicherte Passwort nicht passt («Zuerst gespeichertes Passwort aktualisieren», §8.4); gilt gleich in Übersicht und Tray.
- «Kit erzeugen…»/«Kit erneuern…» → linearer Ablauf: (1) Erklärung, (2) Kit anzeigen (Adresse, Passphrase in Monospace, Hinweis F8), `[Als Datei speichern…]` (Drucken erst nach dem MVP, FR-35, [nach-mvp.md](../milestones/nach-mvp.md)) (Speichern in eine Backup-Quelle wird abgewiesen) und Pflicht-Checkbox «Wiederherstellungs-Kit sicher aufbewahrt»; `[Kit aktivieren]` (erst nach der Checkbox aktiv) führt `key add` aus (bei Erneuern danach `key remove` des alten), (3) Ergebnis. Scheitert es, bleibt das alte Kit gültig (P26) und die Meldung sagt das.

### 8.3 Backups übernehmen (FR-49, E13, P20)

![adopt light](assets/kestic-adopt-light.png)

Aufbau, Breadcrumb «Ziele › NAS › Backups übernehmen», Aktion `[Ausgewählte übernehmen]`:
- Einleitung «Kestic hat auf diesem Ziel Backups gefunden, die auf diesem Rechner nicht angelegt sind.»
- Je Backup Checkbox, Name, «Quelle ‹alt› → ‹neu›», «letzter Snapshot vor n Tagen von Rechner ‹Host›». Beispiel: `[✓]` Dokumente · `/home/owner/Dokumente → /home/user/Dokumente` · vor 2 Tagen von «notebook-alt», mit Warnung «Jünger als 7 Tage und von einem anderen Rechner: Übernehmen heisst, dass der andere Rechner dieses Backup nicht mehr ausführen soll.»; `[ ]` Musik · `/home/owner/Musik → /home/user/Musik` · vor 40 Tagen von «notebook-alt».
- Zeile «Verwaist: 2 Backups ohne Beschreibung – unter ‹Wiederherstellen › Verwaist› durchsuchbar.»

Regeln: Übernommene Backups erhalten eine neue ID, ihre Snapshots wechseln zu ihr (FR-49); ein schon übernommenes Backup erscheint nicht mehr; die Quelle wird ggf. auf den Heimordner des Benutzers abgebildet (z. B. `/home/<neu>/…`, F6) und vor dem Übernehmen angezeigt. Leer: «Keine weiteren Backups auf diesem Ziel».

### 8.4 Gespeichertes Passwort aktualisieren (FR-37 Exit 12, FR-57)

![dialogs a light](assets/kestic-dialogs-a-light.png)

`Kirigami.Dialog` «Gespeichertes Passwort aktualisieren»: Erklärung «Das im Passwortspeicher hinterlegte Passwort für ‹S3› passt nicht (mehr). Das Passwort des Ziels selbst ändert sich dadurch nicht.» · Passwortfeld · `[Prüfen und speichern]` (prüft gegen das Repo, speichert erst bei Erfolg). Getrennt davon «Ziel-Passwort ändern…» (`key passwd`, FR-41, P2).

### 8.5 Sperre aufheben (FR-19, P16)

`PromptDialog` «Sperre aufheben?»: «Ein unterbrochener Lauf (z. B. Absturz oder Ausschalten) hat das Ziel ‹NAS› gesperrt (von diesem Rechner, der Lauf ist beendet). Solange die Sperre besteht, sind keine Backups möglich.» `[Sperre aufheben]` `[Abbrechen]`.

### 8.6 Export als Script (FR-24, F16, P30; nach MVP)

`Kirigami.Dialog` «Konfiguration als Script exportieren»: Auswahl der Backups (Checkboxen, Default alle) · Hinweis «Das Script enthält keine Passwörter; es fragt sie beim Ausführen ab. Es sichert und räumt gemäss Aufbewahrung auf, ohne Kestic.» · `[Speichern unter…]` (System-Dateidialog).

### 8.7 SFTP: unbekannter Host-Schlüssel (P24)

`PromptDialog` «Diesem Server vertrauen?»: Server, Schlüsseltyp, Fingerprint (SHA256, Monospace), «Vergleichen Sie den Fingerprint mit dem des Servers. Danach merkt sich Kestic den Server.» «Den Fingerprint zeigt der Betreiber des Servers bzw. die Oberfläche des NAS unter SSH.» `[Server vertrauen]` `[Abbrechen]`. Kestic speichert den Schlüssel nur in seiner eigenen Datei (`~/.local/share/kestic/known_hosts`), nie in `~/.ssh/known_hosts`.

Hat sich der Schlüssel eines bekannten Servers geändert: kein Dialog, sondern `InlineMessage` (Error) «Der Server meldet sich anders als bisher. Das kann ein Angriff sein. Fragen Sie den Betreiber des Servers.» mit der Datei, die den alten Eintrag enthält, als Detail (AC-M5-01-7). Steht der alte Eintrag nur in Kestics eigener Datei, trägt die Meldung die Aktion `[Schlüssel neu bestätigen…]`; sonst bietet Kestic kein Übernehmen an. Die Aktion öffnet einen `PromptDialog` «Den neuen Schlüssel des Servers übernehmen?»: oben die Warnung (`InlineMessage`, Warning) «Bestätigen Sie nur, wenn Sie wissen, warum sich der Schlüssel geändert hat. Sonst fragen Sie den Betreiber des Servers.»; Server, gespeicherter Schlüssel (Typ), gespeicherter Fingerprint, neuer Schlüssel (Typ), neuer Fingerprint (SHA256, Monospace, auswählbar); «Kestic ersetzt nur den gespeicherten Schlüssel dieses Servers, und nur in seiner eigenen known_hosts-Datei.» und der Hinweis, wo der Fingerprint zu finden ist. `[Neuen Schlüssel übernehmen]` `[Abbrechen]` (Default, hat den Fokus; Return übernimmt nicht). Danach testet das Formular erneut (AC-M6-62-5).

### 8.8 Backup einem anderen Ziel zuweisen (FR-56, M1-S22)

![reassign light](assets/kestic-reassign-light.png)

Einstieg: Backup-Detail › Einstellungen › «Ziel». Breadcrumb «Backups › Persönlicher Ordner › Ziel», Aktion `[Ziel wechseln…]` (erst aktiv, wenn ein anderes Ziel gewählt ist):
- Abschnitt **Aktuelles Ziel:** NAS · REST-Server · 46 Snapshots, mit Status-Icon.
- Abschnitt **Anderes Ziel wählen:** `ListView` mit Einfachauswahl, **ohne Vorauswahl** (beliebig viele Ziele, daher keine Radios): USB-Disk · Laufwerk · nicht eingesteckt; S3 · gespeichertes Passwort passt nicht; darunter `[+ Neues Ziel hinzufügen…]` (→ §9.3, danach zurück).

Regeln:
- `[Ziel wechseln…]` → `PromptDialog` «‹Persönlicher Ordner› auf ‹USB-Disk› sichern?»: «Die Snapshot-Reihe beginnt auf ‹USB-Disk› neu; das nächste Backup sichert alles noch einmal. Die 46 Snapshots bleiben auf ‹NAS› und lassen sich dort weiter wiederherstellen.» `[Abbrechen]` (Default) `[Ziel wechseln]`.
- Alte Snapshots und Metadaten-Snapshots bleiben im alten Repo; FR-49 bietet sie dort zum Übernehmen an (FR-56).
- **Wiederherstellen danach (FR-56, AC-M1-22-4):** Solange das alte Ziel in Kestic angelegt ist, zeigt die Snapshot-Liste des Backups einen zusätzlichen Abschnitt «Frühere Snapshots auf ‹NAS›»; ist es entfernt, sind sie nur noch über «Ziel hinzufügen» + «Backups von diesem Ziel übernehmen» erreichbar.
- Ziel nicht erreichbar oder nicht eingesteckt: Wechsel erlaubt; Status danach «Wartet: Ziel nicht erreichbar» bzw. «Wartet: Quelle nicht verfügbar» (§6.3). Gespeichert wird per `UpdateBackup` (F14).
- Ein Ziel lässt sich erst entfernen, wenn kein Backup mehr darauf zeigt (FR-56); der deaktivierte Eintrag «Ziel entfernen…» nennt im Tooltip und in einer Zeile darunter den Weg: «Zuerst Backups aus Kestic entfernen oder einem anderen Ziel zuweisen».

### 8.9 Verbindung bearbeiten (FR-01, FR-56)

![edit destination light](assets/kestic-edit-destination-light.png)

Formular wie im Assistenten Schritt 3 (§9.1), je Ziel-Typ. `[Speichern]` (= `UpdateDestination`, F14) ist erst aktiv, wenn nach der letzten Änderung `[Verbindung prüfen]` erfolgreich war.

| Ziel-Typ | Felder (Pflicht fett) | Validierung vor «Verbindung prüfen» |
| --- | --- | --- |
| Lokal / Ordner | Name, **Pfad** (Ordnerwahl) | Pfad existiert, beschreibbar, nicht in einer Backup-Quelle |
| Laufwerk | Name, **Pfad**; Laufwerk (Bezeichnung, FS-UUID) nur Anzeige | wie Lokal; Laufwerk eingesteckt |
| SFTP | Name, **Host**, Port (22), **Benutzer**, **Pfad**; Anmeldung: SSH-Schlüssel/Agent (Hinweis auf `ssh-copy-id`) | Host auflösbar; Host-Schlüssel (§8.7) |
| REST-Server | Name, **Adresse** (`https://…`), Benutzer, Server-Passwort | URL-Schema `http(s)`; bei `http` Hinweis «unverschlüsselte Verbindung» |
| S3-kompatibel | Name, **Endpoint**, **Bucket**, Pfad, Region, **Access-Key**, **Secret-Key** | Bucket-Name gültig |
| Generisch | Name, **Repository-URL** (`b2:`, `azure:`, `gs:`, `swift:`, `rclone:`), Umgebungsvariablen (Name, Wert, Schalter «Geheim», P22) | bekanntes Schema; geheime Werte nur im Passwortspeicher |

Das gespeicherte Repo-Passwort wird hier nicht geändert; ein abgelehntes Passwort wird über §8.4 aktualisiert (FR-57).

- Prüfung: erreichbar, Zugangsdaten gültig, Repo-Passwort passt; danach Vergleich der Repo-ID (`restic cat config`, Feld `id`) mit der gespeicherten ID des Ziels (FR-56, P42, AC-M5-05-5, -05-7):
  1. **Gleiche Repo-ID** (neue URL, neuer Host oder Port, neuer Pfad, verschobenes oder kopiertes Verzeichnis): Speichern ohne Rückfrage, alles läuft weiter.
  2. **Andere Repo-ID:** `InlineMessage` (Error) «Unter dieser Adresse liegt ein anderes Repository (ID …, erwartet …).» mit den beiden kurzen IDs (je acht Zeichen; ohne bekannte ID ohne den Zusatz). `[Speichern]` bleibt gesperrt; Aktion `[Als neues Ziel hinzufügen…]` öffnet den Assistenten «Ziel hinzufügen» mit den eingegebenen Werten vorausgefüllt.

  Ein Repo, in das die Snapshots per `restic copy` übertragen wurden, hat eine neue ID und gilt im MVP als anderes Backup-Ziel; das Übernehmen eines solchen Repos kommt nach dem MVP mit FR-14 ([nach-mvp.md](../milestones/nach-mvp.md)).
- **Repo-Passwort passt am neuen Ort nicht:** Meldung «Das Repo-Passwort passt nicht.» Bei unveränderter Adresse dazu die Zeile «Zuerst gespeichertes Passwort aktualisieren» mit Link auf §8.4; bei geänderter Adresse ist es ein anderes Repo oder die falsche Adresse.
- Geänderte Secrets (Passwörter, Keys) werden erst nach erfolgreicher Prüfung im Passwortspeicher ersetzt.
- SFTP mit neuem Host → Host-Schlüssel-Dialog (§8.7).
- Ohne Verbindung (z. B. Laufwerk nicht eingesteckt) lässt sich nur der Anzeigename ändern; Hinweis «Zum Ändern der Verbindung das Ziel erreichbar machen».
- **Eindeutigkeit pro Speicherort:** Jede normalisierte Repository-Adresse (lokaler Pfad inkl. Symlink-/`.`/`..`-Auflösung bzw. REST-URL) darf höchstens von **einem** angelegten Ziel verwendet werden; beim Anlegen, Prüfen oder Bearbeiten wird eine Doppelbelegung unter Verweis auf das bestehende Ziel abgewiesen.
- **Neues Repository im leeren Ordner (`init` beim Bearbeiten):** Fehlt das Repository an dem eingestellten Ort (z. B. nach Löschen des Ordners auf der Festplatte), kann in «Verbindung bearbeiten» über `Repository: [Bestehendes Repository verbinden | Neues Repository erstellen]` bzw. die Aktionsschaltfläche `[Neues Repository erstellen]` direkt am bestehenden Ziel (unter Beibehaltung der `DestinationId`, Backups und gespeicherten Passwörter) ein neues Repository initialisiert werden.

### 8.10 Quelle (FR-28, FR-29, FR-31, F10)

Unterseite «Backups › ‹Backup› › Quelle», Speichern per `UpdateBackup`.

| Feld | Inhalt | Validierung |
| --- | --- | --- |
| Ordner | Pfad + `[Wählen…]` (Ordnerdialog, nur lokale Pfade) | existiert, lesbar; Hinweis bei Verschachtelung mit einer anderen Quelle auf demselben Ziel (FR-31, nur Hinweis) |
| Art | «Ordner» oder «Laufwerk ‹Bezeichnung›» – automatisch erkannt (F10), nur Anzeige | – |

- Quelle ändern → `PromptDialog` «Quelle ändern?»: «Die Snapshot-Reihe bleibt erhalten; das nächste Backup liest den neuen Ordner vollständig ein. Ausschluss-Regeln mit absoluten Pfaden prüfen.» `[Quelle ändern]` `[Abbrechen]`.
- Laufwerk nicht eingesteckt: Anzeige bleibt, `InlineMessage` (Information) «Laufwerk ‹…› ist nicht eingesteckt; das Backup wartet».

### 8.11 Gesamte Konfiguration anzeigen (FR-04)

Nur lesen. `FormLayout` mit Abschnitten Quelle, Ziel, Ausschluss-Regeln (alle, inkl. Expertenregeln), Zeitplan, Laufbedingungen, Aufbewahrung, Wartung des Ziels; jede Zeile mit `›` zur passenden Bearbeitungsseite. Aktionen: `[Befehl anzeigen]` (FR-34), `[Als Text kopieren]` (Konfiguration dieses Backups als TOML-Ausschnitt ohne Secrets).

### 8.12 Snapshot-Liste und Snapshot-Detail (FR-06, FR-07, FR-10)

- **Liste:** nach Datum gruppiert (Heute, Gestern, Diese Woche, Monat); Zeile: Uhrzeit, «n MB neu», Hinweis «bis auf n Dateien, die Kestic nicht lesen durfte» bzw. «Aufbewahrung nicht ausgeführt». Kontextmenü: «Durchsuchen», «Mit vorherigem vergleichen» (deaktiviert beim ältesten Snapshot), «Wiederherstellen…», «Snapshot-ID kopieren» (volle ID, AC-M6-50-3), P2: «Dauerhaft behalten» (FR-46). Abschnitt «Frühere Snapshots auf ‹Ziel›» nach einem Zielwechsel (§8.8).
- **Detail = Durchsuchen** (§7.6): Kopf mit Datum, Grösse, Dauer (nur wenn restic sie im Snapshot führt), Host; im Expertenmodus zusätzlich Snapshot-ID und Tags (AC-M6-50-2).
- Zustände leer/lädt/offline/Fehler gemäss §6.5.

### 8.13 Log (Tab im Lauf-Detail, FR-18)

Monospace, Secrets bereits redacted (ab M6-S12 lesbar aufbereitete Log-Einträge statt roher restic-JSON-Zeilen, Roh-JSON optional im Expertenmodus; AC-M6-12-1, AC-M6-12-3). Werkzeugleiste: `Kirigami.SearchField`, Filter `[Alle ▾]` (Alle · Warnungen · Fehler), `[Log kopieren]`, `[Log-Datei öffnen]` (Standard-Texteditor). Während eines Laufs scrollt die Ansicht mit, bis der Benutzer nach oben scrollt. Leer: «Für diesen Lauf gibt es kein Log» (z. B. nach Ablauf der Aufbewahrung, F13).

### 8.14 Nicht zugeordnete und verwaiste Snapshots (FR-36, FR-49, P20)

![restore select light](assets/kestic-restore-select-light.png)

Gruppen im Abschnitt «Weitere Snapshots» der Liste «Aus welchem Backup?» (§7.6), über alle Ziele: «Nicht zugeordnet», «Verwaist» und, sobald es welche gibt, «Hier nicht angelegte Backups». Jede Gruppe ist eine Zeile wie ein Backup (Symbol, Name, Anzahl, `›`). Ein Klick öffnet die Snapshot-Liste rechts wie bei einem Backup: Zeilen mit `›`, die zum Durchsuchen führen (gleiche Restore-Regeln wie §7.6), keine eigene Seite und keine Schaltfläche «Durchsuchen» je Zeile. Die Liste hat eine Überschrift je Ziel (nicht zugeordnet) bzw. je Backup-ID (verwaist, hier nicht angelegt); tragen zwei Ziele denselben Namen, nennt die Überschrift zusätzlich den Ort. Zeile: Datum, Host, Pfade, im Expertenmodus Tags, dazu der Hinweis «Von Kestic nicht verwaltet» bzw. «Backup hier nicht angelegt». Die Gruppen haben kein Suchfeld.

- **Nicht zugeordnet:** Snapshots ohne eindeutigen Kestic-Tag (z. B. aus einem früheren Script). P2: «Einem Backup zuordnen…» (FR-44).
- **Verwaist** ([glossary.md](../glossary.md)): Snapshots mit Tag `kestic:<id>`, deren Backup-ID weder in der Konfiguration noch in einem Metadaten-Snapshot des Ziels vorkommt. Überschrift je Backup: «Backup ohne Beschreibung auf «Ziel»», darunter «n Snapshots · zuletzt ‹Datum› von ‹Host› · Tag kestic:‹id›» (AC-M6-50-4).
- Leer: «Keine nicht zugeordneten Snapshots» bzw. «Keine verwaisten Backups».

### 8.15 Formulare in M1 (M1-S13, AC-M1-13-1)

M1 baut die Assistenten bereits in reduzierter Form, damit Struktur und Texte nicht doppelt entstehen. Alle Assistenten laufen vollflächig einspaltig ohne Tab-Leiste (`pageStack.layers`), nie als zusätzliche Nebenspalte:

- **Ziel hinzufügen (M1):** Ziel-Typ (nur Lokal und REST) → Ziel-Details mit Prüfung (Felder §8.9) → Backup-Passwort (bei neuem Repo; bei «Vorhandenes verbinden» entfällt dieser Schritt). Kit (4b) kommt mit M6.
- **Erstes Backup anlegen / Neues Backup ohne vorhandenes Ziel (M1):** Ein durchgängiger linearer Assistent ohne verschachtelten Unter-Assistenten: Quelle (§8.10) → Ziel-Typ → Ziel-Details mit Prüfung → Backup-Passwort (bei neuem Repo) → Zusammenfassung mit Ausschluss-Textfeld in restic-Syntax; Ziel und Backup werden erst beim Abschluss angelegt.
- **Neues Backup mit vorhandenem Ziel (M1):** Quelle (§8.10) → Ziel wählen (oder «Neues Ziel hinzufügen…» auf demselben `layers`-Stapel) → Zusammenfassung mit Ausschluss-Textfeld in restic-Syntax (wie Expertenabschnitt §7.3, ohne Linter); einfacher Editor, Zeitplan und Aufbewahrung kommen mit M2/M3, bis dahin Defaults.
- Bearbeiten in M1: Name (Umbenennen-Dialog), Quelle (§8.10), Ausschluss-Textfeld, Verbindung (§8.9 für Lokal und REST; Repo-ID-Abgleich ab M5, AC-M5-09-1).
