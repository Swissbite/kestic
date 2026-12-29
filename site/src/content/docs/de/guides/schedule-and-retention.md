---
title: Zeitplan und Aufbewahrung
description: Automatische Backup-Zeitpläne (stündlich, täglich, mehrtägig oder beim Anschließen eines USB-Laufwerks), Laufbedingungen, Pausieren, Aufbewahrungsregeln, Repository-Wartung und Protokolle.
section: guides
order: 25
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Der **Hintergrunddienst** von Kestic (`kestic daemon`) startet mit Ihrer KDE-Plasma-Sitzung und führt geplante Backups, Wiederholungen und Repository-Wartung automatisch aus – auch wenn das Hauptfenster geschlossen ist. *Die Voreinstellungen von Kestic passen für die meisten Nutzer bereits gut; Sie müssen diese Einstellungen nur bei Bedarf anpassen.*

## Zeitplan

Jedes neue Backup startet standardmäßig mit **Täglich um `12:00`**. Unter **Backup → Zeitplan** stehen zur Wahl:

- **Alle n Stunden (`1`–`23` Stunden):** Läuft alle 1 bis 23 Stunden nach einem gleichmäßigen Zeitraster (intern in Weltzeit / UTC), sodass Sommer-/Winterzeit-Umstellungen niemals einen Lauf auslassen oder verdoppeln.
- **Täglich:** Läuft einmal täglich zur gewählten Ortszeit.
- **An bestimmten Wochentagen:** Läuft an ausgewählten Wochentagen zur gewählten Uhrzeit.
- **Alle n Tage (`2`–`365` Tage):** Läuft alle N Tage zur gewählten Uhrzeit.
- **Beim Anschließen des Laufwerks** *(verfügbar bei externen USB-Laufwerken)*: Startet automatisch ein Backup, sobald Sie das Laufwerk einstecken und einhängen und der gewählte **Mindestabstand** (`1`–`720` Stunden, Standard `24` Stunden) seit dem letzten erfolgreichen Backup vergangen ist.
- **Nur manuell:** Startet nie automatisch; Sie lösen Läufe über **Jetzt sichern** aus.

### Ruhezustand, Herunterfahren, Wiederholungen und Überfällig-Hinweise

- **Nachholen nach Ruhezustand und Herunterfahren:** Geht Ihr Laptop während eines Backups in den Ruhezustand oder fährt herunter, bittet Kestic `restic`, sauber anzuhalten und die Sperre im Repository aufzuheben, damit das nächste Backup nicht blockiert wird. Nach dem Aufwachen oder Hochfahren holt Kestic genau **einen einzigen Backup-Lauf** nach (statt mehrere versäumte Backups direkt hintereinander zu starten), sobald Ziel und Laufbedingungen bereit sind.
- **Automatische Wiederholungen:** Trifft ein geplanter Lauf auf ein vorübergehendes Problem (etwa ein belegtes Repository oder einen nicht erreichbaren Server), wartet Kestic mit steigendem Abstand und versucht es automatisch nach **5 Minuten**, **15 Minuten** und **60 Minuten** erneut, bevor auf den nächsten regulären Termin gewartet wird.
- **Überfällig-Hinweise:** Bei lokalen Ordnern und Netzwerkzielen markiert Kestic ein Backup auf der Übersicht als **überfällig**, wenn es **2 geplante Termine** hintereinander ohne Erfolg verpasst, und zeigt eine Desktop-Benachrichtigung, die sichtbar bleibt, bis Sie sie schließen. Wie viele versäumte Termine diesen Hinweis auslösen, können Sie unter **Kestic einrichten…** (oder abweichend pro Backup) festlegen.
- **Ruhiger Zustand für abgesteckte USB-Laufwerke:** Ein nicht angeschlossenes externes USB-Laufwerk gilt **nie** als **überfällig** – Kestic zeigt stattdessen ruhig **Laufwerk nicht eingesteckt** an. Für jedes geplante Backup (außer **Nur manuell**) auf ein externes USB-Laufwerk ist standardmäßig nach **14 Tagen** ohne Verbindung eine sanfte Erinnerung aktiv (ruhige Anzeige **Laufwerk seit N Tagen nicht eingesteckt** sowie eine Erinnerungs-Benachrichtigung höchstens einmal alle **7 Tage**, solange das Laufwerk getrennt bleibt). Unter **Backup → Zeitplan → Überwachung → Nicht angeschlossenes Laufwerk:** können Sie **Eigene Erinnerungsfrist festlegen (Standard: 14 Tage)** aktivieren und den Zeitraum zwischen `1` und `365` Tagen anpassen.

## Laufbedingungen und Pausieren

Unter **Backup → Laufbedingungen** bestimmen Sie, wann automatische Läufe warten sollen:

- **Nur am Netzstrom (im Akkubetrieb überspringen)** (standardmäßig aktiv, damit geplante Backups den Laptop-Akku nicht leeren).
- **Netzwerkbedingungen** *(werden nur bei Netzwerkzielen angezeigt; bei lokalen Ordnern und USB-Laufwerken automatisch ausgeblendet)*:
  - **Netzwerkverbindung erforderlich** (standardmäßig aktiv für Netzwerkziele),
  - **Bei getaktetem Netzwerk überspringen (z. B. mobiler Hotspot)** und
  - **Erlaubte WLAN-Netzwerke (optional)** (nur sichern, wenn eine Verbindung zu bestimmten vertrauenswürdigen WLAN-Namen / SSIDs besteht).

Wenn Sie manuell auf **Jetzt sichern** klicken, obwohl eine Laufbedingung nicht erfüllt ist, erklärt Kestic die blockierende Bedingung und bietet **Trotzdem ausführen** für diesen einen manuellen Lauf an.

**Zeitpläne pausieren:**

- **Einzelnes Backup:** Öffnen Sie das Backup und klicken Sie auf **Pausieren ▾** (**1 Stunde**, **3 Stunden**, **Bis morgen** oder **Bis ich fortsetze**).
- **Alle Backups:** Klicken Sie auf der Übersicht auf **Zeitpläne pausieren** oder klicken Sie mit der rechten Maustaste auf das Kestic-Symbol im **Systemabschnitt**. Manuelle Backups bleiben auch bei pausierten Zeitplänen möglich.

<h2 id="retention">Aufbewahrung</h2>

**So funktioniert die Aufbewahrung einfach erklärt:** Ohne Aufbewahrung würden sich Backups endlos ansammeln. Mit **Aufbewahrung** behält Kestic häufige Snapshots der letzten Tage (wenn ein Versehen am ehesten auffällt) und weiter zurückliegend nur noch ausgewählte Stände in größeren Abständen (damit Sie auch eine Datei von vor Monaten noch retten können). Da `restic` jeden geänderten Datenblock nur einmal speichert (Deduplizierung), verbraucht die Vorlage **Standard** (`7 tägliche + 4 wöchentliche + 12 monatliche = bis zu 23 Snapshots`) **nicht** den 23-fachen Speicherplatz – gespeichert werden nur die Unterschiede.

**Wann die Aufbewahrung läuft:** Kestic führt `restic forget` automatisch **direkt nach jedem erfolgreichen Backup** aus und entfernt veraltete Snapshots sofort aus der Liste (ist das Repository vorübergehend gesperrt, merkt sich Kestic die ausstehende Aufbewahrung und holt sie beim nächsten Lauf nach). Der freigewordene Speicherplatz wird anschließend bei der geplanten Wartung **Aufräumen (`restic prune`)** tatsächlich freigegeben (siehe Wartung unten).

Wählen Sie unter **Backup → Aufbewahrung** eine Vorlage oder stellen Sie eigene Regeln ein:

| Vorlage | Behaltene Snapshots |
| --- | --- |
| **Standard** *(Voreinstellung)* | **7 tägliche, 4 wöchentliche, 12 monatliche** |
| **Sparsam** | **7 tägliche, 4 wöchentliche** |
| **Lang** | **7 tägliche, 4 wöchentliche, 12 monatliche, alle jährlichen** |
| **Eigene Regeln** | Beliebige Kombination aus Anzahlen (letzte / stündliche / tägliche / wöchentliche / monatliche / jährliche – feste Zahl oder Spalte **Alle**) und Kalenderzeiträumen (unter **Nach Zeitraum** mit **Menge** und **Einheit**, z. B. **30 Tage** – entspricht `--keep-within*`) |

### Wie kombinierte Regeln zusammenwirken

- **Jede passende Regel behält einen Snapshot:** Sind mehrere Regeln aktiv, bleibt ein Snapshot erhalten, sobald **mindestens eine** Regel auf ihn zutrifft. Bei **Standard** (7 tägliche, 4 wöchentliche, 12 monatliche) behält Kestic den jeweils neuesten Snapshot der letzten 7 Tage mit Backup, der letzten 4 Wochen und der letzten 12 Monate.
- **Anzahlen vs. Kalenderzeiträume:** Anzahlregeln (`7 tägliche`, `4 wöchentliche` usw.) zählen **Zeiträume, in denen tatsächlich gesichert wurde** – liegt Ihr Laptop zwei Wochen im Urlaub ausgeschaltet, werden ältere Snapshots **nicht** weggeräumt. Zeitraumregeln (etwa **30 Tage** unter **Nach Zeitraum**, entspricht `--keep-within*`) zählen Kalenderzeit ab dem neuesten Snapshot rückwärts.
- **Eingebaute Schutzmechanismen:**
  - Kestic verlangt immer mindestens eine aktive Behaltensregel (und übergibt niemals `--unsafe-allow-remove-all`), sodass Ihr neuester Snapshot stets geschützt bleibt.
  - Kestic wendet die Aufbewahrung getrennt für jedes Backup an (anhand seines Tags `kestic:<backup-id>` mit `--group-by tags`, sodass ein Umbenennen des Rechners oder Übernehmen auf einen neuen Computer Ihren Verlauf nie zerschneidet). Außerdem löscht es niemals **Metadaten-Snapshots** (`kestic-meta:*`, siehe [Grundbegriffe](../explanation/concepts.md#metadata-snapshots)) oder Snapshots, die ein anderes Backup mitnutzt.
  - Vor dem Speichern zeigt Kestic eine interaktive Vorschau, die erklärt, **welche Regel welchen Snapshot behält**. Kann diese Vorschau nicht ausgeführt werden (etwa weil das Ziel nicht erreichbar ist) und weiß Kestic nicht, dass das Backup keine Snapshots hat, fragt Kestic vor dem Speichern nach, ob Sie **Erneut versuchen**, **Abbrechen** oder **Trotzdem speichern** möchten.

Alle Einzelheiten zum Aufbewahrungs-Algorithmus von restic finden Sie in der [offiziellen restic-Dokumentation zu forgetting snapshots](https://restic.readthedocs.io/en/stable/060_forget.html).

Wenn Sie bestimmte Snapshots manuell (`forget` + `prune`) außerhalb der automatischen Aufbewahrung löschen müssen, siehe [Snapshots löschen](./delete-snapshots.md).

## Wartung

Das Entfernen alter Snapshots aktualisiert die Snapshot-Liste, während **Wartungsläufe** auf jedem Ziel tatsächlich Speicherplatz freigeben und Ihre Sicherungsdateien auf Fehler prüfen:

- **Aufräumen (`restic prune`):** Standardmäßig **wöchentlich am Sonntag um `12:00`**. Löscht endgültig übrige Datenblöcke, die von keinem verbleibenden Snapshot mehr benötigt werden, und gibt Speicherplatz auf Ihrem Laufwerk oder Server frei.
- **Prüfen (`restic check`):** Standardmäßig **monatlich am ersten Sonntag um `12:00`**. Kontrolliert Struktur und Dateikatalog Ihres Backups auf Beschädigungen. Um das Herunterladen von Gigabyte an Daten zu vermeiden (was bei Cloud-Anbietern Abrufgebühren verursachen kann), prüft das geplante **Prüfen** den Katalog ohne erneuten Download jeder Datei (einfaches `restic check`, ohne `--read-data`). *(Erfahrene Nutzer, die eine vollständige oder stichprobenartige Prüfung der Rohdaten wünschen, können `restic check --read-data` oder `--read-data-subset` über [Shell-Umgebung kopieren](./new-computer.md#terminal-use-alongside-kestic) ausführen.)*

**Wartung sofort ausführen:** Für sofortiges **Aufräumen** (`restic prune`) und **Prüfen** (`restic check`) benötigen Sie kein Terminal. Öffnen Sie **Ziele → `<Ziel>`** und klicken Sie im Abschnitt **Wartung** auf **Wartung jetzt ausführen…** (steht nach einem gesperrten Lauf noch eine Aufbewahrung aus, können Sie auch im gelben Warnbanner auf **Aufbewahrung jetzt anwenden…** oder unter **Backups → `<Backup>` → Vollständige Konfiguration anzeigen** auf **Wartung jetzt ausführen…** klicken). Kestic öffnet einen Bestätigungsdialog, der zuerst eine Vorschau im Testlauf berechnet (zu entfernende und zu behaltende Datenblöcke sowie frei werdender Speicher), Ihnen über **Befehl anzeigen** die genauen Befehle zeigt und nach Bestätigung mit **Wartung ausführen** ausstehende Aufbewahrungsregeln anwendet, ungenutzte Daten aufräumt (`prune`) und das Repository prüft (`check`).

**Wenn mehrere Computer ein Ziel teilen:** Mehrere Rechner können parallel auf dasselbe Ziel sichern, aber **Aufräumen** (`restic prune`) braucht exklusiven Zugriff und blockiert vorübergehend Backups anderer Computer. Deshalb stellt Kestic die geplante Wartung automatisch auf **Nur manuell**, sobald Sie ein Ziel verbinden, das bereits Snapshots eines anderen Computers enthält. Geplante Wartung läuft nur bei Netzstrom und ungetakteten Verbindungen; Sie können die Zeitpläne jederzeit unter **Ziele → `<Ziel>` → Wartungszeitplan bearbeiten** anpassen.

Vertiefende Hinweise zur Repository-Wartung bietet die [offizielle restic-Anleitung zu working with repositories](https://restic.readthedocs.io/en/stable/045_working_with_repos.html).

## Verlauf, Protokolle und Befehle lesen

Öffnen Sie **Verlauf**, um jeden Backup-, Wartungs- und Wiederherstellungslauf zu prüfen (filterbar nach Backup, **Probleme**, **Wartung** oder Suchtext; mit `Ctrl+R` oder `F5` aktualisieren Sie überall in Kestic die aktive Ansicht):

- **Ergebnis:** Zeigt, ob der Lauf erfolgreich war, wie lange er gedauert hat und wie viele Dateien und Daten verarbeitet wurden (bzw. wie viele Snapshots entfernt und wie viel Platz bei der Wartung frei wurde), plus Abhilfeaktionen und **Hilfe**-Links im Fehlerfall.
- **Protokoll:** Zeigt leicht lesbare Einträge mit Filtern (**Alle**, **Nur Warnungen**, **Nur Fehler**), Suche (`Ctrl+F`), automatischem Mitlaufen bei aktiven Läufen (pausiert beim Hochscrollen) und **Protokoll kopieren**.
- **Befehle:** Zeigt die genauen `restic`-Befehle und Namen von Umgebungsvariablen (niemals Geheimwerte) dieses Laufs. Sie können Befehle auch schon vor der Ausführung über **Befehl anzeigen** in Aktionsdialogen und `⋮`-Menüs überall in Kestic einsehen.
