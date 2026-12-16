# GUI Hauptbereiche

Teil von [index.md](index.md) (§7). Verbindlichkeit, Referenz-Datensatz (§0.2) und Notation (§0.3): [index.md](index.md). Bilder sind Mockups, nicht normativ. Seitentitel, Breadcrumb und Hamburger-Menü nach §4.1.

## 7. Hauptbereiche

### 7.1 Übersicht

![overview light](assets/kestic-overview-light.png)
![overview dark](assets/kestic-overview-dark.png)
![overview running dark](assets/kestic-overview-running-dark.png)

Aufbau:
- Kopfzeile der Spalte: kein Titel; Aktion `[▶ Alle jetzt sichern]`, links daneben, wenn nicht alle Backups starten können, der Grund «Nur 1 von 3 Backups können jetzt starten.» (im schmalen Layout in der unteren Leiste) (`☰` steht auf allen Seiten an derselben Stelle, [struktur.md](struktur.md) §4.1).
- `InlineMessage` (Warning): «Für das Ziel ‹S3› gibt es kein Wiederherstellungs-Kit. Ohne Kit sind die Daten bei Verlust des Passworts nicht mehr lesbar.» `[Kit erzeugen…]` (im Datensatz deaktiviert, Zusatz «Zuerst gespeichertes Passwort aktualisieren», §8.2) `[Später]` `×`.
- Überschrift (Heading 1): Status-Icon + Gesamtstatus «1 Backup fehlgeschlagen»; bei Warnungen jeder Art «1 Backup braucht Aufmerksamkeit» / «%1 Backups brauchen Aufmerksamkeit» ([zustaende.md](zustaende.md) §6.2); Untertitel «Persönlicher Ordner gesichert vor 2 Stunden · Fotos wartet».
- Karten, eine pro Backup: Icon nach Quellentyp, Name, «Quelle → Ziel», Statuszeile (Icon + Text, §6.2), «Nächstes Backup: …», Hauptknopf, `⋮`. Im Datensatz:
  - Persönlicher Ordner · `~ → NAS` · Gesichert · vor 2 Stunden · Nächstes Backup: morgen 12:00 · `[▶ Jetzt sichern]`
  - Fotos · `/media/fotos → USB-Disk` · Wartet: Quelle nicht verfügbar · Nächstes Backup: sobald eingesteckt · `[▶ Jetzt sichern]` deaktiviert (Grund steht in der Statuszeile, §7.2). Hat ein Backup mehrere Gründe zu warten, steht jeder als eigene Textzeile unter der Statuszeile, nicht im Tooltip; ist «Jetzt sichern» deaktiviert und nennt keine Zeile den Grund, steht er als Textzeile darunter
  - Projekte · `~/Projekte → S3` · Fehlgeschlagen: Passwort abgelehnt · Nächstes Backup: Mo 16.11. 20:00 · `[Gespeichertes Passwort aktualisieren…]`

Regeln:
- Karten (`Kirigami.Card`/`CardsLayout`) nur hier: heterogene Infos + Aktion pro Backup. Sonst Listen.
- Läuft ein Backup: Karte zeigt `ProgressBar`, «42 % · 1,2 GB von 3 GB · noch etwa 4 Minuten» (P5) und `[■ Abbrechen]` statt «Jetzt sichern». Die Restzeit steht nur da, wenn restic sie liefert.
- Solange restic Dateien sucht (Phase `scanning`, [restic-integration.md](../restic-integration.md) «Fortschritt beim Sichern»): Balken ohne festen Endpunkt (`indeterminate`) auf Karte und im Backup-Detail, darunter die durchgesehene Menge «247,6 GB · 142 032 Dateien bisher», keine Prozentzahl. Die Überschrift heisst «Persönlicher Ordner: sichert · Dateien werden durchgesehen», der Untertitel neben Fehlern «Läuft gerade: Persönlicher Ordner». Ist die Suche fertig, wechselt die Anzeige zu Prozent und bleibt dort; die Prozentzahl fällt nie. Ist ein Lauf vor dem Ende der Suche fertig, bleibt die Anzeige bis zum Ende ohne Prozentzahl.
- **Keine Doppelmeldung:** Fehler und Überfälligkeit eines Backups stehen nur auf seiner Karte (Statuszeile + Handlungsknopf), die Überschrift fasst zusammen. `InlineMessage`s nur für Themen ohne Karte: Kit fehlt; nach MVP mit FR-51 auch restic-Update verfügbar (Information, `[Aktualisieren…]`, F20); blockierende Zustände in der Zustandsleiste (§6.1).
- **Dauerhafter Fehler** (z. B. Exit 12, F2): Der Handlungsknopf aus FR-37 ersetzt «Jetzt sichern» auf Karte und im Detail («Gespeichertes Passwort aktualisieren…»); «Trotzdem jetzt sichern» bleibt im `⋮`-Menü.
- **«Alle jetzt sichern»** startet alle Backups, die laufen können, und überspringt die anderen mit einer Meldung (`showPassiveNotification`, auch im Verlauf): «2 Backups übersprungen: Fotos (Quelle nicht verfügbar; Quelle anschliessen), Projekte (gespeichertes Passwort passt nicht; auf der Karte «Gespeichertes Passwort aktualisieren…» wählen)», je Backup Grund und behebende Aktion; die Meldung steht auch als `InlineMessage` (Information) über der Überschrift, bis der Benutzer sie schliesst. Gleiches im Tray.
- Kit-Hinweis: «Später» und «×» blenden ihn für 7 Tage aus, danach wieder; im Ziel-Detail bleibt er dauerhaft sichtbar.
- Leer: Willkommensseite (§9.1).

### 7.2 Backups: Liste und Detail

![backups light](assets/kestic-backups-light.png)
![backups dark](assets/kestic-backups-dark.png)

Aufbau Liste (linke Spalte, ohne Kopfleistentitel):
- `InlineViewHeader`: «3 Backups» `[+ Neues Backup…]`.
- Zeile je Backup: Icon nach Quellentyp (`user-home`, `folder`, `drive-harddisk`), Name, Statustext als zweite Zeile, Status-Icon; Kontextmenü (Rechtsklick, Menü-Taste) = `⋮`-Einträge.

Aufbau Detail (rechte Spalte), Titel «Persönlicher Ordner» im Breadcrumb, Aktionen in der Kopfzeile der Spalte `[▶ Jetzt sichern]` `[⏸ Pausieren ▾]` `⋮` («Jetzt sichern» nur dort, nicht zusätzlich im Inhalt):
- Statuszeile «Gesichert · vor 2 Stunden · 312 MB neu»; darunter «Nächstes Backup morgen um 12:00 · nur am Strom und mit Netzwerk».
- Abschnitt **Snapshots:** die 2 neuesten Snapshots («Heute 12:00 · 312 MB neu ›», «Gestern 12:00 · 45 MB neu ›» – Klick öffnet direkt den Snapshot-Browser `Snapshots › <Backup> › <Datum>`), darunter «Alle 46 Snapshots anzeigen ›» (wechselt direkt in den Tab **Snapshots** mit vorausgewähltem Backup und geöffneter Snapshot-Liste, §7.6 und §8.12; keine eigene doppelte Snapshot-Liste unter «Backups»). Bei laufendem Abruf ruhiger Ladehinweis; bei Fehler oder Offline-Zustand stiller Rückfall auf «Alle Snapshots anzeigen ›».
- Abschnitt **Einstellungen** (je Zeile Wert + `›`): Quelle «~ (Ordner)» (§8.10) · Ausschluss-Regeln «3 Ordner, 2 Vorlagen» (§7.3) · Zeitplan «täglich 12:00 · am Strom, mit Netzwerk» (§7.4) · Aufbewahrung «7 tägliche, 4 wöchentliche, 12 monatliche» (§7.5) · Ziel «NAS (REST-Server)» (§8.8) · «Gesamte Konfiguration anzeigen» (§8.11).
- **Gefahrenbereich** (FR-48, P3; EN «Danger Zone»): abgesetzter Abschnitt am Seitenende mit negativem Hintergrund, `[Backup komplett löschen…]`; nie im `⋮`-Menü.

Regeln:
- **`⋮`:** «Vorschau: Was würde gesichert?» (FR-17), «Umbenennen…» (`PromptDialog` mit Textfeld), «Befehl anzeigen» (FR-34), «Aus Kestic entfernen…» (§12.3).
- Fehler → `InlineMessage` (Error) mit Text aus FR-37 und Handlung, z. B. «Gespeichertes Passwort aktualisieren…» (§8.4), «Erneut versuchen», «Sperre aufheben…» (§8.5).
- Verschachtelte Quellen (FR-31) → `InlineMessage` (Warning) in beiden Backups, nur Hinweis (P9).
- **Pausieren ▾:** «1 Stunde», «3 Stunden», «Bis morgen», «Bis ich fortsetze» (FR-13a). Pausiert → `[▶ Fortsetzen]`, Status «Pausiert seit … (bis …)».
- **«Jetzt sichern» bei nicht erfüllten Laufbedingungen** (FR-13b): `PromptDialog` «Trotzdem jetzt sichern?» – «Bedingung nicht erfüllt: am Strom (Akku 34 %).» `[Trotzdem sichern]` `[Abbrechen]`.
- **Quelle oder Ziel nicht verfügbar** (FR-30, FR-29 verweist darauf): «Jetzt sichern» ist überall (Karte, Detail, Tray) **deaktiviert**; der Grund steht sichtbar in der Statuszeile («Wartet: Quelle nicht verfügbar») und zusätzlich im Tooltip (HIG: nie nur Tooltip). Ändert sich der Zustand zwischen Anzeige und Klick, meldet Kestic sofort (Ereignis `ManualRunBlocked`). Grundlage ist der Verfügbarkeitsstatus im Daemon: Quelle über Mount- und UDisks2-Ereignisse, Ziel über den letzten Vorab-Check; erneuert bei Netzwerkwechsel und beim Öffnen von Fenster oder Tray-Menü, höchstens alle 60 Sekunden (AC-M3-04-11).

### 7.3 Ausschluss-Regeln (FR-02, F12, M2)

![excludes light](assets/kestic-excludes-light.png)

Aufbau, Breadcrumb «Backups › Persönlicher Ordner › Ausschluss-Regeln», Aktionen `[Vorschau…]` `[Speichern]`:
- `InlineViewHeader` «Diese Ordner nicht sichern» `[+ Ordner hinzufügen…]`; Liste mit `[🗑]` je Zeile: `~/Downloads`, `~/.cache`, `~/Videos/Rohmaterial`.
- Abschnitt **Vorlagen:** `[✓]` Cache-Ordner ausschliessen (mit CACHEDIR.TAG) · `[✓]` Papierkorb ausschliessen · `[ ]` Nur dieses Dateisystem (`--one-file-system`; Hilfezeile «Andere Laufwerke und Einhängepunkte unterhalb der Quelle werden nicht gesichert.») · `[ ]` Dateien ausschliessen, grösser als `[2]` `[GB ▾]`. Die Vorlagen stehen auch im einfachen Modus.
- Einfacher Modus: Zeile «ⓘ 3 weitere Regeln in restic-Syntax. Zum Bearbeiten Expertenmodus einschalten…».
- **Expertenmodus** (zusätzlicher Abschnitt derselben Seite, K2): «Regeln in restic-Syntax (Globs, `**`, `!`Ausnahme, `$VAR`; kein Regex)» ⓘ; Code-Eingabe mit Zeilennummern, Beispiel: 1 `$HOME/.var` · 2 `!$HOME/.var/app/org.darktable.Darktable` · 3 `.git`; Hinweis «⚠ Zeile 2: Diese Ausnahme wirkt nicht, weil ‹$HOME/.var› ganz ausgeschlossen ist» (M2-S03); `[✓]` Gross-/Kleinschreibung ignorieren (`--iexclude`); `[✓]` Ordner mit Datei ‹.nobackup› ausschliessen (`--exclude-if-present`); `[Pfad testen…]`.

Regeln:
- Hinweise als `InlineMessage` (Warning) mit Zeilennummer; nur Hinweis, Speichern bleibt möglich (P9). Linter FR-27 (P2) nutzt dieselbe Stelle.
- «Expertenmodus einschalten…» → `PromptDialog` (K2), danach erscheint der Abschnitt.
- «Vorschau…» = Dry-Run (FR-17) als Unterseite: Dateianzahl, Grösse, grösste ausgeschlossene Ordner; abbrechbar. Liegen Einhängepunkte unterhalb der Quelle, steht darunter die Liste «Einhängepunkte unterhalb der Quelle» mit «Wird gesichert», «Wird nicht gesichert (nur dieses Dateisystem)» oder «Wird nicht gesichert (ausgeschlossen)» je Zeile (AC-M6-47-2, AC-M6-47c-1). Massgebend ist die Dateiliste des Probelaufs, nicht eine eigene Auswertung der Regeln.
- «Pfad testen…»: Pfad eingeben → «wird gesichert» / «ausgeschlossen durch Zeile n». Der Test prüft nur die Regeln; sind Marker-Dateien, Cache-Ordner, die Grössenregel oder «Nur dieses Dateisystem» gesetzt, nennt das Ergebnis sie in einem Satz «Dieser Test prüft nicht: …» (AC-M6-47-3).
- Ordner-Regeln werden als absolute, verankerte Pfade geschrieben (P8).
- **Explizites Speichern** (U18): Editoren für Backups haben `[Speichern]`; der Zwischenstand lebt nur in der GUI; Speichern = D-Bus-Aufruf `UpdateBackup` (F14), Validierung in `core`. Verlassen mit ungespeicherten Änderungen → `PromptDialog` «Änderungen speichern?» `[Speichern]` `[Verwerfen]` `[Abbrechen]`. `[Speichern]` und `[Schliessen]` stehen nur in den Seitenaktionen (breit in der Kopfzeile der Spalte, schmal in der Fusszeile, [struktur.md](struktur.md) §4.1), nicht zusätzlich im Formular (Entscheid 2026-11-20).

### 7.4 Zeitplan und Laufbedingungen (FR-03, FR-13, F1)

![schedule light](assets/kestic-schedule-light.png)

Aufbau (`FormLayout`, rechtsbündige Labels), Breadcrumb «Backups › Projekte › Zeitplan», Aktion `[Speichern]`:
- Häufigkeit: `[An bestimmten Wochentagen ▾]` · Tage: `[Mo]`…`[So]` · Uhrzeit: `[20:00]` · Nächste Termine: «Mo 16.11. 20:00 · Mi 18.11. 20:00 · …».
- Abschnitt **Laufbedingungen** – «Nur sichern, wenn:» `[✓]` am Strom · `[✓]` mit dem Netzwerk verbunden · `[ ]` keine getaktete Verbindung (z. B. Hotspot) · `[ ]` in diesen Netzwerken: `[Heim-WLAN ✕]` `[+ Netzwerk…]`; Hinweis «Ist das Ziel nicht erreichbar, wartet Kestic und versucht es später erneut.»
- Abschnitt **Überwachung** – «Überfällig melden nach: `[2]` verpassten Terminen».

| Häufigkeit (ComboBox) | Felder |
| --- | --- |
| Täglich | Uhrzeit |
| An bestimmten Wochentagen | Tage (Toggle-Knöpfe, mind. einer), Uhrzeit |
| Alle n Tage | «Alle [n] Tage» (SpinBox 2–365), «ab [Datum]» (Datumswähler, Default heute), Uhrzeit |
| Alle n Stunden | «Alle [n] Stunden» (SpinBox 1–23, Default 1; Zusammenfassung «Stündlich» bei 1, «Alle N Stunden» bei 2–23) |
| Nur manuell | keine; Hinweis «Kestic meldet nie ‹überfällig›» |

- ComboBox statt vier Radios (HIG ≤ 3).
- Netzwerkliste aus NetworkManager (bekannte Verbindungen).

### 7.5 Aufbewahrung (FR-05, M2-S06)

![retention light](assets/kestic-retention-light.png)

Aufbau, Breadcrumb «Backups › Persönlicher Ordner › Aufbewahrung», Aktionen `[Vorschau…]` `[Speichern]`:
- Vorlage: `[Standard ▾]`, darunter «7 tägliche, 4 wöchentliche, 12 monatliche Snapshots».
- Abschnitt **Nach Anzahl: «die letzten n … behalten»** – SpinBoxes Snapshots, stündliche, tägliche `[7]`, wöchentliche `[4]`, monatliche `[12]`, jährliche (+ `[ ]` alle); bei Vorlage «Standard» schreibgeschützt mit diesen Werten.
- Abschnitt **Nach Zeitraum: «alle … der letzten Dauer behalten»** – alle `[ ]` `[Tage ▾]`, tägliche `[ ]` `[Monate ▾]` usw.
- `InlineMessage` (Information): «‹Die letzten 7 täglichen› = die 7 jüngsten Tage mit Snapshot, auch mit Lücken. ‹Tägliche der letzten 7 Tage› = nur aus den letzten 7 Tagen.»

| Feld | Flag | Eingabe |
| --- | --- | --- |
| Snapshots (Anzahl) | `--keep-last n` | SpinBox, leer = nicht gesetzt |
| stündliche / tägliche / wöchentliche / monatliche / jährliche (Anzahl) | `--keep-hourly/-daily/-weekly/-monthly/-yearly n` | SpinBox + Checkbox «alle» = `unlimited` |
| alle (Zeitraum) | `--keep-within <dauer>` | Zahl + Einheit (Stunden, Tage, Monate, Jahre) → `48h`, `30d`, `6m`, `2y` |
| stündliche / tägliche / … (Zeitraum) | `--keep-within-hourly/-daily/-weekly/-monthly/-yearly <dauer>` | wie oben |

| Vorlage | Regeln |
| --- | --- |
| Standard (Default) | `--keep-daily 7 --keep-weekly 4 --keep-monthly 12` |
| Sparsam | `--keep-daily 7 --keep-weekly 4` |
| Lang | `--keep-daily 7 --keep-weekly 4 --keep-monthly 12 --keep-yearly unlimited` |
| Eigene Regeln | frei |

- Vorlage ≠ «Eigene Regeln» → Felder schreibgeschützt mit den Werten der Vorlage; Ändern eines Felds schaltet auf «Eigene Regeln».
- Validierung: mindestens eine Regel, sonst `InlineMessage` (Error) und `[Speichern]` deaktiviert.
- **Vorschau** (`forget --dry-run`): Tabelle Snapshot · Ergebnis («Behalten» `emblem-ok-symbolic` / «Entfernen» `edit-delete`) · Grund («täglich», «monatlich», «jüngster»).
- **Bestätigung beim Speichern** (P10): würde die Vorschau Snapshots entfernen, `PromptDialog` «n Snapshots werden beim nächsten Lauf endgültig entfernt» mit Liste; sonst ohne Dialog.

### 7.6 Snapshots (FR-06, FR-07, FR-10, FR-36, F5, F6, P18–P20)

![restore select light](assets/kestic-restore-select-light.png)
![restore light](assets/kestic-restore-light.png)
![restore overwrite dark](assets/kestic-restore-overwrite-dark.png)
![compare light](assets/kestic-compare-light.png)
![restore search light](assets/kestic-restore-search-light.png)
![restore states light](assets/kestic-restore-states-light.png)

**Snapshot wählen** (zwei Spalten):
- Beim Öffnen des Tabs über die Navigationsleiste gilt: Bei genau 1 eingerichteten Backup (oder 0 Backups bei eingerichteten Zielen) wird die Übersicht geladen und ein einzelnes Backup direkt vorausgewählt. Bei 2 oder mehr eingerichteten Backups bleibt beim Tab-Wechsel zunächst kein Backup ausgewählt und es werden keine `restic snapshots`-Aufrufe ausgelöst; links zeigt jedes Backup bis zum Abruf den Zielnamen statt einer Snapshot-Anzahl, darunter bietet «Weitere Snapshots» den Eintrag «Ziele nach weiteren Snapshots durchsuchen» («Nicht zugeordnete, verwaiste oder Backups anderer Rechner») neben `[Aktualisieren]` im Kopf. Rechts steht in der breiten Ansicht ein ruhiger Platzhalter («Backup auswählen» / «Wählen Sie links ein Backup aus, um seine Snapshots anzuzeigen.») ohne Breadcrumb-Leiste. Erst ein Klick oder `Return` auf ein Backup lädt dessen Snapshots und öffnet sie rechts (ein Direktsprung über `Backups › <Backup> › Alle Snapshots anzeigen` wählt weiterhin sofort das gewünschte Backup aus).
- Links «Aus welchem Backup?»: je Backup Name · Anzahl Snapshots (bzw. Zielname vor dem Abruf) · `›` (Persönlicher Ordner 46, Fotos 12, Projekte 30); Abschnitt «Weitere Snapshots»: «Nicht zugeordnet (FR-36) · 8 ›», «Verwaist (FR-49, P20) · 2 ›» (§8.14).
- Rechts Titel «Persönlicher Ordner», Aktion `[Vergleichen…]`: Suchfeld «Datei oder Ordner suchen» (P18; Beschreibung für Screenreader: «In Snapshots dieses Backups suchen») fest im Kopf der Seite, ausserhalb des scrollenden Inhalts (Return startet die Suche, Ctrl+F setzt den Fokus hinein). Wie auf jeder Seite scrollt ein Bedienelement, das den Fokus erhält (Tab, Shift+Tab, Ctrl+F oder programmatisch), in den sichtbaren Teil seiner Seite. Snapshots nach Datum gruppiert (Heute 12:00 · 312 MB neu; Gestern 12:00 · 45 MB neu; Diese Woche: Mo 09.11. 12:00 …).

**Durchsuchen** (Liste mit Breadcrumb wie die Detailansicht in Dolphin, keine Baumansicht – HIG, U8), Breadcrumb in der Kopfleiste «Snapshots › Persönlicher Ordner › 15.11.2026 12:00», Aktion `[Auswahl wiederherstellen…]`:
- Pfadzeile «⌂ › home › user › Dokumente» + Feld «Filtern».
- Tabelle: Checkbox · Name · Grösse · Geändert (z. B. `[✓]` Steuern · – · 03.11.2026; `[ ]` Lebenslauf.odt · 48 KB · 12.10.2026). Im Tabellenkopf links von «Name» ein dreiwertiges Kästchen «Alles auswählen» (keine / einige / alle markiert), dazu Ctrl+A: markiert alle Einträge des gezeigten Ordners, auch noch nicht geladene, bei einem Filter die passenden; ein Klick bei «alle» hebt die Markierung des Ordners auf (AC-M4-03-8). Grösse und Geändert sind so breit wie ihr längster Text, damit der Name in einer schmalen Spalte Platz hat.
- Auswahlzeile «3 Elemente ausgewählt (2 hier, 1 in ‹Bilder›) · [Auswahl anzeigen] · [Auswahl aufheben]».
- Auswahl bleibt beim Wechsel des Ordners erhalten; «Auswahl anzeigen» listet sie. `[Auswahl wiederherstellen…]` ist ohne Auswahl deaktiviert (Tooltip «Zuerst Dateien oder Ordner auswählen»). Ist jeder Eintrag des obersten Ordners des Snapshots markiert und nichts ausserhalb, heisst die Aktion `[Alles wiederherstellen…]` und stellt den ganzen Snapshot wieder her wie «Wiederherstellen…» im Kontextmenü (AC-M4-05-26); das Kontextmenü ist damit nicht der einzige Weg dazu.

**Dialog «3 Elemente wiederherstellen»** (`Kirigami.Dialog`, eine Ebene; Vorschau inline, kein weiterer Dialog):
- «Wohin»: `(•)` In neuen Ordner `[~/Wiederhergestellt/Persönlicher Ordner 2026-11-15 12-00]` `[Wählen…]` (ist der gewählte Ordner nicht leer: «In einen Ordner») · `( )` An ursprünglichen Ort (`/home/user/…`) mit «Vorhandene Dateien: `[Nie überschreiben ▾]`» (Nie · Wenn älter · Wenn verändert · Immer).
- Vorschau (läuft automatisch, Pflicht bei Originalort oder nicht leerem Ordner): z. B. «117 Dateien neu · 3 vorhandene Dateien werden nicht überschrieben» `[Liste ▾]`.
  Liegen unter den Pfaden, in die die Wiederherstellung schreibt, Einhängepunkte eines anderen Dateisystems, nennt die Vorschau sie als Warnung, z. B. «Unter ‹~/NAS› ist ein anderes Dateisystem eingehängt. Die Wiederherstellung schreibt auch dorthin.» Die Warnung verhindert nichts (AC-M6-59-1).
- Fuss: `[Jetzt wiederherstellen]` `[Abbrechen]`; im Kopf der Schliessen-Knopf ✕ des Dialogs (Kirigami-Standard; Abbrechen, ✕ und Esc schliessen). Tab-Reihenfolge wie auf dem Bildschirm, der Schliessen-Knopf zuletzt nach «Jetzt wiederherstellen» (AC-M4-05-27).

Regeln:
- Default neuer Ordner (F5); dort kein Probelauf, weil nichts überschrieben wird (die Vorschau liefert nur Zielvorschlag und Prüfung). Bei «An ursprünglichen Ort» oder einem nicht leeren gewählten Ordner läuft die Vorschau (`--dry-run`) **immer** (AC-M4-05-4); der Daemon erzwingt sie (AC-M4-05-14); der Knopf ist erst nach der Vorschau aktiv. Vorschautext passt zum Modus: «werden nicht überschrieben» bei «Nie» (Begriff wie AC-M4-05-3), «werden überschrieben» sonst; bei Überschreiben heisst der Knopf «Überschreiben und wiederherstellen» (negativer Stil, Abbrechen ist Default, Hinweis «nicht rückgängig»).
- Der Überschreib-Modus gilt nur für diesen Restore; der Dialog startet immer mit «Nie überschreiben» (P19b).
- Anderer Benutzername (F6): Vorschlag auf den Heimordner des Benutzers abgebildet (z. B. `/home/<neu>/…`), Hinweis «Original: `/home/<alt>/…`». Fehlt der abgebildete Ordner, ist «An ursprünglichen Ort» erst nach Wahl eines Ordners möglich; Kestic legt keinen Ordner ungefragt an (P19a).
- Ordnerwahl über den System-Dateidialog (Portal; kein Kestic-Dialog); nur lokale Ordner. Liefert er einen Netzwerkordner (`smb://`, `sftp://`), bleibt der bisherige Ordner und der Dialog sagt «Netzwerkordner wie smb:// lassen sich nicht direkt wählen. Den Ordner zuerst einbinden oder einen lokalen Ordner wählen.» (AC-M4-05-28; direkt ins Netz: [nach-mvp.md](../milestones/nach-mvp.md)).
- Weist die Vorschau den Ordner ab (AC-M4-05-25), bietet der Fehler statt «Erneut versuchen» die Aktion «In neuen Ordner», die den neuen Ordner wählt; die Abweisung käme bei einem neuen Versuch wieder. Bei einer Auswahl, die restic nicht treffen kann (Namen, die kein UTF-8 sind) oder die zu gross ist, bietet er «Ordner wiederherstellen» mit dem Ordner darüber.
- **Ablauf:** Restore ist ein Lauf (Tray, Fortschrittsanzeige, Verlauf). Die Seite zeigt eine `InlineMessage` (Information, Icon `document-revert`) mit Fortschritt, Geschwindigkeit (aus dem Zuwachs von `bytes_restored`, AC-M4-05-30) und `[Abbrechen]`; abgebrochen → `InlineMessage` (Information, Icon `process-stop`) «Wiederherstellen abgebrochen», unterbrochen → Information mit Icon `state-offline` (AC-M4-05-29); Ende → `InlineMessage` (Positive) «120 Dateien wiederhergestellt nach ~/Wiederhergestellt/Persönlicher Ordner 2026-11-15 12-00» `[Ordner öffnen]` (ein langer Pfad wird in der Mitte gekürzt, höchstens 60 Zeichen) (Dolphin via `Qt.openUrlExternally`); Fehler → `InlineMessage` (Error) nach §9.4. Endet der Restore mit Fenster im Hintergrund, zusätzlich Systembenachrichtigung (lange Aufgabe, HIG-Ausnahme).
- **Vergleichen:** «Vergleichen…» schaltet die Snapshot-Liste in einen Auswahlmodus (Checkboxen, genau zwei; Leiste «2 von 2 gewählt» + `[Unterschiede anzeigen]` + `[Abbrechen]`); zusätzlich im Kontextmenü eines Snapshots «Mit vorherigem vergleichen». Ergebnis: Tabelle mit Spalte «Änderung» (Icon + Text: neu / geändert / entfernt, dazu «Typ geändert» und «Inhalt geändert, Metadaten unverändert» bei den restic-Buchstaben `T` und `?`) und Pfad (restic meldet je Änderung keine Grösse); Filter-Chips nach Art mit Anzahl.
- **Snapshots löschen…** (#385, FR-16, FR-48, NFR-08): Bei eingerichteten Backups schaltet «Snapshots löschen…» die Snapshot-Liste in einen Mehrfachauswahl-Modus auf einem Ziel (gegenseitig exklusiv mit «Vergleichen…»; Leiste «n gewählt» + `[Löschen…]` + `[Abbrechen]`; `Esc` beendet); zusätzlich im Kontextmenü eines Snapshots «Snapshot löschen…» (beides deaktiviert bei `read_only`-Ziel oder belegtem Ziel). Der Bestätigungsdialog lädt zuerst die Vorschau (betroffene Snapshots, geschätzter freigegebener Platz, Zusatzwarnung wenn alle verbleibenden Snapshots eines Backups entfernt würden), nennt Snapshot-Anzahl und unwiderrufliche Entfernung und setzt den Standardfokus auf «Abbrechen» (NFR-08).
- **Suche** (`find`, P18): Ergebnisliste mit Pfad relativ zur Quelle des Snapshots («Dokumente/bericht.pdf») und Snapshot-Datum (flach, eine Zeile je Datei und Snapshot), ohne eigenes Suchfeld: gesucht wird nur im Suchfeld der Snapshot-Liste. Der Kopf zeigt in einer Zeile neben «Filtern» den Suchtext («Suche nach ‹bericht›»), sobald Treffer da sind, mit ihrer Anzahl («14 Treffer für ‹bericht› in 7 Snapshots»), bei Platzmangel gekürzt; er ist so hoch wie der Kopf mit dem Suchfeld daneben. Solange die Suche läuft, ersetzt ein Lade-Platzhalter mit `[Abbrechen]` die Ergebnisse; nichts wird über alte Ergebnisse gezeichnet. `[Anzeigen]` öffnet den Ordner im Snapshot und markiert den Treffer (bekannte Grenze: nur unter den ersten 2 200 Einträgen des Ordners). `[Wiederherstellen…]` daneben öffnet den Wiederherstellen-Dialog für diesen Treffer; per Tastatur bietet das Kontextmenü des Treffers (Menü-Taste, Shift+F10, Rechtsklick) «Anzeigen» und «Wiederherstellen…». Unter der Liste steht der Hinweis «Eine gelöschte Datei finden: nach einem Teil ihres Namens oder nach ihrem Ordner suchen. Der neueste Snapshot steht zuoberst; sein Treffer ist die zuletzt gesicherte Fassung.» Der Suchtext gilt wörtlich als Teil des Pfads, ohne Rücksicht auf Gross-/Kleinschreibung («steuer» findet «Dokumente/Steuern» und die Einträge darin); `*`, `?`, `[`, `\` und `!` sind keine Platzhalter, ein führendes `/` beginnt ein Pfadsegment. Gesucht wird in den Snapshots des Backups im aktuellen Ziel. Bekannte Grenze: ein in NFC getippter Text findet keinen Namen in NFD (Regel: [dbus-api.md](../dbus-api.md), `find`).
- **Grosse Listen** (Ordnerinhalt, Suchtreffer, Unterschiede, `[Liste ▾]` der Vorschau): laden seitenweise beim Scrollen, nie abgeschnitten. Das Feld «Filtern» filtert nach Text im Pfad, die Chips bei Unterschieden und Vorschau nach Art. Gefiltert wird im Daemon, die Anzahl ist immer genau («12 von 25 000»). Ist eine Liste zu gross, um sie zu halten, steht statt ihr «Zu viele Einträge für die Anzeige (n). Einen Unterordner wählen oder enger suchen.»; die Zahlen darüber bleiben vollständig (dbus-api.md, Speichergrenze).
- **Als Ordner einhängen…** (#552, #627): In `RestoreSnapshotsPage` (Kontextmenü und Seitenaktion im `⋮`-Menü) sowie `RestoreBrowsePage` steht «Als Ordner einhängen…» zur Verfügung (`MountDestination`); ist das Ziel bereits eingehängt, wechselt die Beschriftung auf «Im Ordner öffnen» (in `RestoreBrowsePage` sichtbar neben «Auswahl wiederherstellen…» und «Befehl anzeigen») und öffnet den Snapshot-Ordner direkt in Dolphin. Ein aktiver Mount erscheint als Banner (`ActiveMountBanner`) mit `[Ordner öffnen]` (`snapshots/`-Übersicht in Dolphin via `Qt.openUrlExternally`), `[Befehl anzeigen]` und `[Aushängen]` sowie im Systemabschnitt; fehlt FUSE, erklärt eine Fehlermeldung die fehlende Systemkomponente (`fuse3`).

### 7.7 Ziele (FR-01, FR-11, FR-15, FR-19, FR-35, FR-45, FR-49)

![destinations light](assets/kestic-destinations-light.png)

Aufbau Liste: `InlineViewHeader` «3 Ziele» `[+ Ziel hinzufügen…]`; je Ziel Icon nach Typ (Laufwerk `drive-removable-media`, Ordner `folder`, SFTP/REST `network-server`, Cloud `folder-cloud`), Name, Zustand als zweite Zeile (§6.4): NAS «Erreichbar · 1 Backup», USB-Disk «Laufwerk nicht eingesteckt», S3 «Gespeichertes Passwort passt nicht · kein Kit».

Aufbau Detail, Titel «NAS», Aktionen `[Verbindung prüfen]` `⋮`:
- Statuszeile «Erreichbar · REST-Server · rest:https://…».
- Zeile «Repository ‹ID› · Format-Version 2»: die ID steht auch, wenn das Ziel nicht erreichbar ist; die Format-Version nur bei erreichbarem Ziel (AC-M6-51-1).
- **Backups auf diesem Ziel:** «Persönlicher Ordner · Gesichert ›».
- **Wartung:** «Aufräumen · sonntags 12:00 · zuletzt heute 12:30 ›», «Prüfen · am ersten Sonntag im Monat · zuletzt 01.11. ›» (im Expertenmodus «Aufräumen (prune)» und «Prüfen (check)») (§8.1), `[Wartung jetzt ausführen…]`.
- **Sicherheit:** «Wiederherstellungs-Kit · erzeugt am 01.11.2026 ›» (§8.2).
- **Weitere:** «Backups von diesem Ziel übernehmen ›» (§8.3).

Regeln:
- `⋮`: «Verbindung bearbeiten…» (§8.9), «Gespeichertes Passwort aktualisieren…» (§8.4), «Sperre aufheben…» (nur bei veralteter Sperre, §8.5), «Befehl anzeigen» (FR-34), «Shell-Umgebung kopieren» (Kommentarzeile «In eine eigene, neue Terminal-Sitzung einfügen.», dann `unset`- und `export`-Zeilen für restic in einer eigenen Shell, Bestätigung als Toast «Shell-Umgebung in die Zwischenablage kopiert», FR-34, M6-S60), «Ziel entfernen…» (§12.3; deaktiviert mit Tooltip, solange Backups darauf zeigen, §8.8).
- «Wartung jetzt ausführen…» → `PromptDialog` mit Vorschau (wie §8.1), da `forget`/`prune` Daten endgültig entfernen.
- Im Expertenmodus zeigt «Wartung» die restic-Begriffe in Klammern (`prune`, `check`) und Expertenoptionen (FR-47, P2).

### 7.8 Verlauf (FR-18, FR-34, F4)

![history light](assets/kestic-history-light.png)

Aufbau Liste: Filter `[Alle Backups ▾]` + checkable `Kirigami.Chip`s «Probleme», «Wartung»; Suchfeld; Läufe nach Tag gruppiert, Zeile = Status-Icon · Uhrzeit · Backup bzw. «Wartung ‹Ziel›» · zweite Zeile Dauer oder Kurzstatus (Heute: 12:30 Wartung NAS · 18 Minuten; 12:00 Persönlicher Ordner · 3 Minuten. Gestern: 12:00 Persönlicher Ordner · Gesichert – bis auf 2 Dateien, die Kestic nicht lesen durfte. Freitag, 13.11.: 20:05 Projekte · Passwort abgelehnt).

Aufbau Detail, Titel «Lauf vom 14.11.2026, 12:00», Aktionen `⋮`:
- Statuszeile «Gesichert – bis auf 2 Dateien, die Kestic nicht lesen durfte. · 4 Minuten 12 Sekunden»; darunter «Persönlicher Ordner · 45 MB hinzugefügt». Keine zweite Zusammenfassung.
- Feste Tabs (`QQC2.TabBar`, vom Benutzer nicht schliess- oder verschiebbar, «immutable tabs» der HIG):
  - **Ergebnis:** «1 248 neu · 312 geändert · …»; «Nicht lesbare Dateien» mit `[Zu Ausschluss-Regeln hinzufügen…]` je Datei (`~/.local/share/…/lock`, `~/VM/disk.qcow2`).
  - **Log** (§8.13).
  - **Befehle** (FR-34, für alle): Aufruf, z. B. `nice -n 10 ionice -c 3 /usr/bin/restic backup …`, «14.11.2026, 12:00 · Beendet mit Code 3 · 4 Minuten 12 Sekunden» (Startzeit · Exit-Code · Dauer, AC-M6-50-1), `[Kopieren]`.

Lauf-Arten ([glossary.md](../glossary.md)), gleiche Seite mit festen Tabs Ergebnis · Log · Befehle:

| Lauf-Art | Listenzeile / Titel | Statuszeile | Tab «Ergebnis» |
| --- | --- | --- | --- |
| Backup | «12:00 Persönlicher Ordner» / «Lauf vom 14.11.2026, 12:00» | Backup-Zustand (§6.2) + Dauer; darunter Backup · hinzugefügte Datenmenge | neu · geändert · unverändert; nicht lesbare Dateien mit `[Zu Ausschluss-Regeln hinzufügen…]` |
| Wartung | «12:30 Wartung NAS» / «Wartung vom 15.11.2026, 12:30» | «Aufgeräumt und geprüft» bzw. «Aufgeräumt» / «Geprüft» (je nach ausgeführten Schritten), sonst «Abgeschlossen» (nur offene `forget` oder älterer Lauf ohne gespeichertes Ergebnis) · 18 Minuten, bzw. Fehler (§6.4); darunter das Ziel (der Titel nennt nur das Datum) | je Backup entfernte Snapshots («Persönlicher Ordner: 2 Snapshots entfernt»), freigegebener Platz («Aufräumen: 1.3 MB freigegeben», nur wenn restic ihn nennt), Ergebnis der Prüfung («Prüfen: keine Fehler gefunden») |
| Restore | «14:10 Wiederherstellung Persönlicher Ordner» bzw. ohne Backup-Bezug (nicht zugeordneter oder verwaister Snapshot) «14:10 Wiederherstellung von NAS» / «Wiederherstellung vom 15.11.2026, 14:10» | «120 Dateien wiederhergestellt · 2 Minuten» bzw. Fehler | Ordner der Wiederherstellung `[Ordner öffnen]`, Anzahl neu / überschrieben / nicht überschrieben |
| Metadaten | «Backup-Beschreibung gespeichert» / «Beschreibung vom …» | «Gespeichert» bzw. «ausstehend» (FR-49) | betroffenes Backup und Ziel |

Regeln:
- **«Zu Ausschluss-Regeln hinzufügen…»** (F4) → `PromptDialog`: zeigt die Regel, die entsteht (Ordner → Ordner-Regel; Datei → Expertenregel mit absolutem Pfad, auch ohne Expertenmodus sichtbar als «weitere Regel»), Folge «Wird ab dem nächsten Backup nicht mehr gesichert. Bestehende Snapshots bleiben unverändert.» `[Hinzufügen und speichern]` `[Abbrechen]` (speichert sofort = `UpdateBackup`).
