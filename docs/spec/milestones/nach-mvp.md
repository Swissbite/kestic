# Nach MVP

Teil von [backlog.md](../backlog.md).

Noch nicht in Meilensteine geschnitten. Sortiert nach dem Leitprinzip (Entscheid 2026-12-02): «GUI» für Funktionen der Oberfläche, «Shell-Weg» für Profi-Optionen über den dokumentierten Shell-Weg statt exotischer GUI-Optionen, und «Gestrichen» für abgelöste oder entfallene Punkte. Reihenfolge innerhalb der Gruppen offen.

## GUI

| ID / Kennung | Herkunft | Anforderung |
| --- | --- | --- |
| FR-14 | P2 | `restic copy` zwischen Zielen; dazu ein umgezogenes Repo mit neuer Repo-ID übernehmen (Abgleich der Snapshots über `original`, Bestätigung, neues Kit; früher M5-S09). Erkennung umgezogener Repos beim Bearbeiten einer Verbindung (Abgleich der bekannten Snapshots, Hinweis «Umgezogenes Repository erkannt», Zustand «Kit fehlt» nach dem Umzug, Feld «Passwort des neuen Repositorys»): im MVP vergleicht Kestic nur die Repo-ID (FR-56) |
| FR-22 | P2 | Trigger «externe Disk eingesteckt» |
| FR-23 | P2 | Import bestehender Konfiguration |
| FR-27 | P2 | Linter für Ausschluss-Regeln |
| FR-32 | P2 | Ausschluss-Regeln kopieren / Vorlagen |
| FR-35 | M6-Kickoff | Kit **drucken**: `v0.6.0` zeigt das Kit und exportiert es als Datei |
| FR-38 | M6-Kickoff | «Erwartung für das erste Backup kommunizieren»: Dauer und Fortsetzen nach Unterbrechung (die Grössenschätzung hat AC-M6-01-5) |
| FR-41a | P2 (#386) | Alltags-Passwort eines Ziels ändern (`key passwd` bzw. sicherer Schlüssel-Schreibpfad: neuen Key anlegen, prüfen, speichern, alten entfernen); allgemeines Key-Management (Keys auflisten, beliebige Keys hinzufügen/entfernen) bleibt unter «Shell-Weg» (FR-41) |
| FR-44 | P2 | Fremde Snapshots einem Backup zuordnen |
| FR-51 | P2 | Wöchentliche Prüfung auf neue restic-Releases mit Hinweis im Tray (früher M5-S08); im MVP aktualisiert `[Jetzt aktualisieren]` |
| FR-54 | P2 | Fortschritt in der Taskleiste |
| FR-55 | P2 | Keine Systembenachrichtigung bei aktivem Fenster |
| – | P2 | SFTP mit SSH-Schlüssel, der eine Passphrase hat, ohne ssh-agent: Passphrase im Passwortspeicher (im MVP nur Schlüssel ohne Passphrase oder ssh-agent, [architecture.md](../architecture.md) «Secrets») |
| – | P2 | «Tastenkürzel einrichten…» im Hauptmenü: Editor für alle Tastenkürzel ([ui/stil-und-texte.md](../ui/stil-und-texte.md) §13.1) |
| – | P2 | Wiederherstellen direkt in einen Netzwerkordner (`smb://` u. a.) aus dem System-Dateidialog; nicht über kio-fuse, das jede Datei erst lokal puffert (doppelter Platz) und bei Netzfehlern schlecht abbricht (Entscheid auf #154) |
| FR-09 | Luxus | Auto-Exclude-Presets mit Ausnahmen |
| FR-25 | Luxus | Snapshot in Dolphin browsen |
| FR-26 | Luxus | Grössen-Explorer |
| – | Luxus | «Frühere Versionen…» im Kontextmenü von Dolphin: zeigt die Versionen einer Datei über alle Snapshots (gleiche Fassungen zusammengefasst) und bietet «Diese Version speichern unter…» über `restic dump`; überschreibt nie still |
| FR-48 | P3 | Danger Zone – Backup komplett löschen |
| #211 | M6-Kickoff | Zeitplan: häufigere Optionen als täglich (stündlich, alle n Stunden) |
| #222 | M6-Kickoff | UI-Spec-Lücken für die Zeit nach 1.0 (Hinweise auf veraltete Daten, Datums-Tooltips, Verlaufs-Chip, Tray ausblenden, Log folgen) |
| – (U-Tasten) | M6-Kickoff | Ctrl+R und F5 (Aktualisieren): die GUI aktualisiert über Signale des Daemons |
| B13 (iii) | UX-Review (#107) | Ziele, die nur Anhängen erlauben (append-only, unveränderlich; #387): ein Schalter, der `forget` und `prune` auslässt (in M6 eine bekannte Einschränkung im README, AC-M6-13-9) |
| B15 | UX-Review (#107) | Grund verpasster Termine (Rechner aus, Ruhezustand, Ziel nicht erreichbar, Laufbedingungen) auf der Karte und in der Benachrichtigung «überfällig» («4 Termine verpasst – Rechner war aus»); braucht eine Aufzeichnung je Termin im Planer (in M6 nur «Zuletzt erfolgreich», S42) |
| B19 | UX-Review (#107) | Filter «Gelöschte Dateien» im Bereich «Wiederherstellen»: vergleicht den neuesten Snapshot mit der Platte und listet, was dort fehlt |
| M6-S13 (#402) | Aus M6 verschoben | Handbuch auf der Website, F1 und «Handbuch» im Menü, Kapitel; im MVP bleiben `kestic --help` und `kestic(1)` (M6-S13). Ort der Hilfe (Website, KHelpCenter, GitHub-Wiki) und Aufteilung (Erklärung, Anleitungen, Fehlerbehebung und FAQ) entscheidet der Maintainer neu; Deutsch: #389. Auch die Handbuchseite `kestic(1)` ist in M6 auf Englisch und wird nach dem MVP ins Deutsche übersetzt, sobald die Texte stabil sind (#239) |
| M6-S40e (#342) | Aus M6 verschoben | Einheitliche Darstellung: Texte mit Anführungszeichen, Layout von «Befehl anzeigen», Zeilennummern |
| M6-S47b (#353) | Aus M6 verschoben | «Nur dieses Dateisystem» als Vorgabe auch für «Neues Backup», mit Zeile in der Zusammenfassung |
| M6-S47c (#355) | Aus M6 verschoben | Vorschau des Backups: dritter Zustand «ausgeschlossen» bei Einhängepunkten |
| M6-S48 (#266) | Aus M6 verschoben | Sperre eines anderen Rechners: Halter zeigen, veraltete fremde Sperre aufheben |
| M6-S52 (#275) | Aus M6 verschoben | «Über Kestic» erklärt den Namen |
| M6-S64 (#384) | Aus M6 verschoben | Aufbewahrung: Hinweis bei Regeln pro Stunde und einem selteneren Zeitplan |
| M6-S66 (#207) | Aus M6 verschoben | CA- und Client-Zertifikatsfelder für HTTP-Ziele (bis dahin: Zertifikatsspeicher des Systems und eine Meldung, die sagt, was zu tun ist, AC-M6-11-4; die Anleitung wird ein Eintrag der Hilfe, AC-M6-13-5) |

## Shell-Weg

| ID / Kennung | Herkunft | Anforderung |
| --- | --- | --- |
| FR-16 | P2 | Ausschluss-Regeln rückwirkend anwenden (`rewrite --forget`) |
| FR-20 | P2 | Pre/Post-Hooks |
| FR-40 | P2 | `check --read-data-subset` |
| FR-41 | P2 | Allgemeines Key-Management (Keys auflisten, beliebige Keys hinzufügen/entfernen; «Alltags-Passwort ändern» ist eine eigene GUI-Story unter «GUI», FR-41a / #386) |
| FR-43 | P2 | Bandbreitenlimits |
| FR-47 | P2 | Expertenoptionen für `prune` |
| B13 (ii) | UX-Review (#107) | «Mit restic prüfen» bei «Pfad testen»: `backup --dry-run -vv` auf genau diesen Pfad, damit auch Marker-Dateien und Grössenregeln geprüft sind (in M6 nennt «Pfad testen» nur, was es nicht prüft, AC-M6-47-3) |
| B13 (iv) | UX-Review (#107) | `--iexclude` je Regel (Gross- und Kleinschreibung ignorieren); mehrere Marker-Dateien je Backup |

## Gestrichen

| ID / Kennung | Herkunft | Anforderung |
| --- | --- | --- |
| M6-S07 (#233) | Aus M6 verschoben | Export als Shell-Script (FR-24); im MVP deckt die Shell-Umgebung (M6-S60, #380) den Shell-Weg ab |
| FR-46 | P2 | Snapshot dauerhaft behalten: gestrichen, da Kestic ausser `kestic:<id>` und `kestic-meta:<id>` keine eigenen Tag-Konventionen führt, weil restic keinen nativen Schutz gegen Löschen bietet |

## Infrastruktur & Qualität

| ID / Kennung | Herkunft | Inhalt |
| --- | --- | --- |
| FR-50 | P2 | Diagnose-Export |
| FR-52 | P3 | Daemon als eigenes Binary ohne Qt |
| – | P2 | Flatpak ([architecture.md](../architecture.md) «Packaging», «Secrets») |
| #195 | M6-Kickoff | SFTP: weniger Host-Schlüssel-Prüfungen pro Lauf, gleichzeitige Erreichbarkeitsprüfungen (erst messen) |
| #194 | M6-Kickoff | Refactorings und Tests aus den Resten von M5 |
| #216 | M6-Kickoff | i18n: Deutsch mit Eszett in `po/de`, Schweizer Deutsch als `de_CH` erzeugen, neue Sprache als Pull Request mit einer Datei |
| #217 | M6-Kickoff | Website: Englisch, Deutsch und Schweizer Deutsch nach Browser-Sprache |
| #83 | M6-Kickoff | Spec bereinigen und ins Englische übersetzen |
| – (F2) | M6-Kickoff | AC für «übrige Fehler» nachtragen: Platte voll und unbekannte Exit-Codes sperren den fälligen Termin nicht dauerhaft (gebaut und getestet, Nachvollziehbarkeit) |
| – (P5) | M6-Kickoff | AC für die Fortschrittsregeln nachtragen (gebaut und getestet, Nachvollziehbarkeit) |

---

## Zurückgestellte Story-ACs (unverändert aus M6)

**Halt vor `restic unlock` (M6-S48):** Das Aufheben einer fremden Sperre ist ein Schreibpfad. Vor der Umsetzung legt der Agent den Entwurf als Halt-Issue vor (wie #242): welche Sperre als veraltet gilt, der Text der Bestätigung, der genaue Befehl. Umgesetzt wird erst nach der Antwort des Maintainers; S48 ist eine vom Maintainer geprüfte Story.

### M6-S07 Export als Shell-Script
- **AC-M6-07-1** (FR-24, F16) – *Gegeben* `b1` mit Ausschluss-Regeln, *wenn* exportiert wird, *dann* (a) enthält das Script die Regeln inline (Heredoc), (b) enthält es die Repo-Adresse, und (c) enthält es `backup` und `forget` mit Tag `kestic:b1`, `--group-by tags` und der vollständigen Aufbewahrung (alle gesetzten `--keep-*`-Regeln, P30) · Test: Unit (Snapshot-Test)
- **AC-M6-07-2** (FR-24, F16) – *Gegeben* das Script, *wenn* es nach Secrets und `kestic secret get` durchsucht wird, *dann* (a) findet sich keines von beiden, und (b) werden Secrets per `read -s` abgefragt · Test: Unit
- **AC-M6-07-3** (FR-24) – *Gegeben* ein `PATH` ohne `kestic`, *wenn* das Script mit Passwort über die Standardeingabe gegen ein Temp-Repo läuft, *dann* (a) entsteht ein Snapshot mit `kestic:b1`, und (b) greifen die Ausschluss-Regeln · Test: Integration
- **AC-M6-07-4** (FR-24) – *Gegeben* das Script, *wenn* `bash -n` darauf läuft, *dann* (a) Exit 0 · Test: Unit
- **AC-M6-07-5** (FR-24) – *Gegeben* ein Backup, *wenn* das Menü des Backups geöffnet wird, *dann* (a) enthält es «Konfiguration als Script exportieren…», und (b) öffnet der Eintrag einen Speichern-Dialog mit einem Dateinamen-Vorschlag aus dem Backup-Namen · Test: GUI-Smoke
- **AC-M6-07-6** (FR-24) – *Gegeben* ein gewählter Pfad, *wenn* gespeichert wird, *dann* (a) hat die Datei die Rechte 0700 (nur der Besitzer, ausführbar), (b) beginnt sie mit `#!/usr/bin/env bash`, und (c) fragt Kestic vor dem Überschreiben einer bestehenden Datei nach und schreibt bei Ablehnung nichts · Test: Unit (Dateirechte) + GUI-Smoke

### M6-S13 Handbuch (F1, #63), ohne Kommandozeilen-Hilfe
- **AC-M6-13-1** (F1) – *Gegeben* der Quellbaum, *wenn* die Website gebaut wird, *dann* (a) liegt das Handbuch als Markdown in `site/` (Astro) und erscheint unter `/kestic/docs/`, und (b) bricht der Bau bei toten internen Links ab · Test: Integration (Site-Bau in der CI, nicht Teil von `just verify`)
- **AC-M6-13-2** (F1) – *Gegeben* das Handbuch, *wenn* seine Kapitel aufgelistet werden, *dann* gibt es (a) «Erstes Backup einrichten», (b) «Dateien wiederherstellen», (c) «Neuer Rechner und Wiederherstellungs-Kit», (d) «Ziele» (je Typ), (e) «Ausschluss-Regeln», (f) «Zeitplan und Aufbewahrung», (g) «Fehlerbehebung» mit einem Abschnitt je Eintrag der Fehlertabelle (AC-M6-11-1; die App verlinkt ihn) und (h) «Eigener Server mit eigenem Zertifikat» · Test: Unit (Kapitel und Anker gegen die Fehlertabelle)
- **AC-M6-13-3** (F1, U9) – *Gegeben* Kestic der Version X, *wenn* F1 gedrückt oder im Hauptmenü «Handbuch» gewählt wird, *dann* (a) öffnet der Standardbrowser die Handbuchseite dieser Version (Adresse aus der Version abgeleitet; Entwicklungsstände öffnen `/kestic/docs/`), (b) wirkt F1 auf jeder Seite gleich, und (c) zeigt Kestic ohne Browser die Adresse zum Kopieren · Test: GUI-Smoke (Öffner-Attrappe prüft die Adresse) + Unit (Adresse aus Version). Die Aufteilung der Seiten nach Version (Pfad je Release) legt die Story fest.
- **AC-M6-13-5** (F1, #63) – *Gegeben* das Kapitel «Eigener Server mit eigenem Zertifikat», *wenn* es gelesen wird, *dann* (a) erklärt es Schritt für Schritt, eine private Zertifizierungsstelle systemweit mit `update-ca-certificates` zu installieren (Datei nach `/usr/local/share/ca-certificates/`, `sudo update-ca-certificates`), (b) sagt es, dass Kestic im MVP kein eigenes Feld für CA- oder Client-Zertifikate hat, und (c) ist es von der Meldung in AC-M6-11-4 aus erreichbar · Test: Unit (Kapitel, Anker, Link)
- **AC-M6-13-6** (F1) – *Gegeben* ein Mensch ohne restic-Kenntnisse, *wenn* er mit dem Handbuch allein ein Backup einrichtet und eine Datei wiederherstellt, *dann* (a) findet er die Antworten ohne weitere Hilfe · Test: manuell
- **AC-M6-13-7** (F1, UX-Review #107, B13 (iii)) – *Gegeben* das Handbuch, *wenn* der Abschnitt «Bekannte Einschränkungen» gelesen wird, *dann* (a) nennt er, dass Ziele, die nur Anhängen erlauben (append-only, unveränderlich), im MVP nicht unterstützt werden, weil Aufbewahrung und Wartung `forget` und `prune` aufrufen, und (b) verweist das Kapitel «Ziele» darauf · Test: Unit (Textprüfung, Anker)

### M6-S48 Sperre eines anderen Rechners (#107, B14)
Halt vor der Umsetzung (Abschnitt «Halt vor `restic unlock` (M6-S48)» oben in diesem Kapitel); vom Maintainer geprüfte Story. Die ACs geben die Empfehlung aus dem Review wieder; die Antwort auf das Halt-Issue bestätigt oder ändert sie, bevor Code entsteht. Spec: ändert FR-19 in [requirements.md](../requirements.md) und P16 («veraltet» umfasst heute nur Sperren des eigenen Hosts, deren Prozess nicht mehr läuft; neu kommt die veraltete Sperre eines anderen Hosts dazu), [ui/zustaende.md](../ui/zustaende.md) §6.4, [ui/nebenseiten.md](../ui/nebenseiten.md) §8.5 und [ui/hauptbereiche.md](../ui/hauptbereiche.md) §7.7 (Halter im Detail).
- **AC-M6-48-1** (FR-19, #107, B14) – *Gegeben* eine Sperre im Repository, *wenn* der Daemon das Ziel prüft, *dann* (a) meldet er den Halter: Host, Benutzer, PID, erstellt, zuletzt erneuert (aus `restic list locks` und `restic cat lock`), und (b) zeigt das Ziel-Detail diese Angaben · Test: Integration (Sperre eines anderen Hosts als Fixture) + GUI-Smoke
- **AC-M6-48-2** (FR-19, NFR-08, #107, B14) – *Gegeben* die Sperre eines anderen Hosts, die als veraltet gilt (Empfehlung, vom Halt zu bestätigen: wie bei restic seit mehr als 30 Minuten nicht erneuert), *wenn* «Sperre aufheben…» gewählt und bestätigt wird, *dann* (a) nennt der `PromptDialog` Host und Alter der Sperre, (b) ruft Kestic `restic unlock` ohne `--remove-all` auf, und (c) ändert Abbrechen nichts · Test: Integration (Aufrufprotokoll) + GUI-Smoke
- **AC-M6-48-3** (FR-19, NFR-08, #107, B14) – *Gegeben* die Sperre eines anderen Hosts, die nicht veraltet ist, *wenn* das Ziel-Detail gezeigt wird, *dann* (a) ist «Sperre aufheben…» deaktiviert mit sichtbarem Grund, und (b) enthält kein Aufruf von Kestic `--remove-all` · Test: GUI-Smoke + Unit (Suchtest)
- **AC-M6-48-4** (FR-19, #107, B14) – *Gegeben* die Texte, *wenn* sie durchsucht werden, *dann* (a) heisst die Aktion überall «Sperre aufheben…» · Test: Unit (Suchtest über `msgid`/`msgstr`)
