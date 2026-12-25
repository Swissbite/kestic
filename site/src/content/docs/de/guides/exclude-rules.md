---
title: Ausschluss-Regeln
description: Standardmäßig ausgeschlossene Ordner, eingebaute Vorlagen, optionale Platzhaltermuster (Globs) und wie !-Ausnahmen in restic wirken.
section: guides
order: 24
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

**Ausschluss-Regeln** halten Ihre Backups schnell, schlank und frei von vorübergehendem Ballast, indem sie Dateien überspringen, die Sie nicht wiederherstellen müssen (wie Caches, Papierkorb oder Build-Ausgaben).

## Standardmäßige Ausschluss-Regeln

Wenn Sie ein neues Backup anlegen, startet Kestic mit sinnvollen Voreinstellungen, sodass Sie nicht alles von Grund auf festlegen müssen:

- **Programm-Caches (`$HOME/.cache`)** – vorübergehende Dateien von Programmen und Webbrowsern in Ihrem persönlichen Ordner (`$HOME` steht für Ihren persönlichen Ordner).
- **Ihr Ordner Downloads** (automatisch aus Ihren Desktop-Einstellungen ermittelt, üblicherweise `Downloads` in Ihrem persönlichen Ordner).
- **Cache-Ordner (`--exclude-caches`)** – jeder Ordner, den Programme als temporären Cache markieren (über eine Standarddatei `CACHEDIR.TAG`).
- **Papierkorb-Ordner** – Ihr Desktop-Papierkorb und versteckte Papierkorb-Ordner auf Laufwerken (`$HOME/.local/share/Trash` und `**/.Trash-*`).
- **Nur dieses Dateisystem (`--one-file-system`)** – verhindert, dass ein Backup in andere Laufwerke, Netzwerkfreigaben oder virtuelle Systemordner unterhalb Ihres Quellordners hineinläuft.
- **Eigenes lokales Repository (automatisch)** – liegt ein lokales Ziel-Repository innerhalb einer Backup-Quelle, schließt Kestic es automatisch als Letztes aus, sodass sich ein Backup niemals selbst sichert.

> **Hinweis zu Downloads:** Ihr Ordner **Downloads** wird standardmäßig übersprungen. Wenn Sie dort wichtige Rechnungen, Dokumente oder Fotos aufbewahren, entfernen Sie ihn beim Anlegen oder später jederzeit unter **Backup → Ausschluss-Regeln** aus **Diese Ordner ausschließen**.

Sie können jede der benutzerkonfigurierbaren Voreinstellungen jederzeit unter **Backup → Ausschluss-Regeln** entfernen oder anpassen.

## Ordner und eingebaute Vorlagen

Ohne aktivierten Expertenmodus bietet Ihnen **Backup → Ausschluss-Regeln** übersichtliche Bedienelemente in **Diese Ordner ausschließen** und **Vorlagen**:

- **Diese Ordner ausschließen (`Ordner hinzufügen…`):** Wählen Sie direkt aus den Ordnern Ihrer Backup-Quelle aus, um einen oder mehrere Ordner auszuschließen, nach Namen zu filtern oder versteckte Ordner anzuzeigen; bereits ausgeschlossene Ordner (und übergeordnete Ordner mit ausgeschlossenen Unterordnern als teilweise markiert) werden in der Liste gekennzeichnet (Pfade innerhalb Ihres persönlichen Ordners werden als `$HOME/...` gespeichert).
  - **Ordner aus Expertenregeln übernehmen…** *(erscheint, sobald Ihre Expertenregeln verankerte einfache Ordnerpfade enthalten)*: Öffnet eine Vorschau aller übernehmbaren Pfade (`/` oder `$HOME/…` vor einer `!`-Ausnahme), die sich ohne Änderung des Sicherungsverhaltens in **Diese Ordner ausschließen** verschieben lassen, und listet daneben Regeln auf, die in den **Expertenregeln** bleiben (mit Begründung wie Glob-Muster oder `!`-Ausnahme). Funktioniert sowohl im normalen Modus als auch im **Expertenmodus**; Änderungen werden mit **Speichern** übernommen.
  - **Erkennung fehlender Ordner & Nicht mehr vorhandene bereinigen…:** Ist Ihre Backup-Quelle erreichbar, prüft Kestic automatisch die ausgeschlossenen Ordner (sowie verankerte einfache Pfade in den **Expertenregeln**) und markiert Einträge auf der Platte, die es nicht mehr gibt, mit **Ordner existiert nicht mehr** (und zählt fehlende Pfade in den **Expertenregeln**). Ist ein Laufwerk oder Quellordner gerade getrennt, bleibt Kestic ruhig und meldet keine Ordner als fehlend. Über **Nicht mehr vorhandene bereinigen…** wählen Sie betroffene Einträge im Dialog **Nicht mehr vorhandene Ordner bereinigen** zum Entfernen aus und übernehmen die Änderung mit **Speichern**.
- **Vorlagen:**
  - **Cache-Ordner ausschließen (mit `CACHEDIR.TAG`)** (`--exclude-caches`): überspringt mit `CACHEDIR.TAG` markierte Cache-Ordner.
  - **Nur dieses Dateisystem** (`--one-file-system`): überspringt andere Laufwerke und Einhängepunkte unterhalb eines Quellordners.
  - **Papierkorb-Ordner ausschließen:** überspringt Desktop-Papierkorbverzeichnisse.
  - **Dateien ausschließen, die größer sind als** (`--exclude-larger-than`): überspringt einzelne Dateien oberhalb einer gewählten Grenze (in `KB`, `MB`, `GB` oder `TB`).
- **Vorschau:** ermittelt schon vor einem Backup, wie viele Dateien und wie viel Speicherplatz Ihre aktuellen (auch noch ungespeicherten) Regeln abdecken – und listet eingehängte Dateisysteme unter Ihrer Quelle auf, die übersprungen werden.

**Diese Ordner ausschließen**, **Vorlagen** und **Expertenregeln** werden **kombiniert** (sie wirken gemeinsam, nicht entweder-oder) – das Einschalten des **Expertenmodus** fügt eigene Musterregeln hinzu, ohne bereits aktivierte Ordner oder Vorlagen zu ersetzen.

## Wie Kestic Ausschluss-Regeln kombiniert und ordnet

*Sie nutzen nur **Diese Ordner ausschließen** und **Vorlagen**? Dann können Sie den Rest dieser Seite überspringen – Kestic regelt die Reihenfolge automatisch. Die folgenden Abschnitte erklären das Zusammenspiel, wenn Sie im **Expertenmodus** eigene Muster hinzufügen.*

Wenn Kestic `restic backup` startet, schreibt es eine `--exclude-file` (oder `--iexclude-file`, wenn **Groß-/Kleinschreibung ignorieren** aktiv ist) in genau dieser Reihenfolge:

1. **Diese Ordner ausschließen** (in der aufgeführten Reihenfolge),
2. **Papierkorb-Ordner ausschließen** (sofern unter **Vorlagen** aktiviert),
3. **Expertenregeln** (von oben nach unten, genau wie eingegeben) und
4. **Automatischer Schutz des eigenen Repositories** (immer ganz am Schluss, damit eine `!`-Regel Ihr eigenes lokales Repository niemals wieder einschließen kann).

Da **Diese Ordner ausschließen** vor den **Expertenregeln** steht und ganze Verzeichnisse ausschließt, öffnet `restic` einen dort aufgeführten Ordner gar nicht erst – eine `!`-Ausnahme in den **Expertenregeln** kann keinen Unterordner und keine Datei darin wieder einschließen. Wenn Sie den Großteil eines Ordners ausschließen, aber einen Unterordner oder eine Datei behalten möchten, entfernen Sie den Ordner aus **Diese Ordner ausschließen** und schreiben stattdessen `ordner/*` gefolgt von `!ordner/behalten` in die **Expertenregeln**.

Die übrigen Vorlagen- und Expertenschalter werden als eigene `restic`-Flags übergeben (`--exclude-caches`, `--one-file-system`, `--exclude-larger-than`, `--exclude-if-present`). Sie wirken unabhängig von der Ausschlussdatei und **können durch `!`-Ausnahmen nicht aufgehoben werden**.

## Expertenregeln und konkrete Musterbeispiele

Das Aktivieren des **Expertenmodus** (**Kestic einrichten…** oder **Expertenmodus aktivieren…**) schaltet in **Ausschluss-Regeln** den vollständigen restic-Mustereditor frei (kombiniert mit bereits eingestellten Ordnern und Vorlagen):

- **Expertenregeln (ein Muster pro Zeile):** unterstützt Dateinamen-Platzhalter (`*` für beliebigen Text, `?` für ein Zeichen, `**` für beliebige Unterordner-Tiefe), Umgebungsvariablen wie `$HOME` und `!`-Ausnahmen (einfache Dateinamen-Platzhalter wie im Dateimanager, sogenannte Glob-Muster – keine regulären Ausdrücke).
- **Groß-/Kleinschreibung ignorieren (`--iexclude`)** *(an restic über `--iexclude-file` übergeben)*: macht alle Ordner- und Musterausschlüsse unabhängig von Groß- und Kleinschreibung.
- **Ordner mit Markierungsdatei ausschließen (`--exclude-if-present`):** kommagetrennte Dateinamen (zum Beispiel `.nobackup, .restic-exclude`), die dazu führen, dass jeder Ordner mit einer solchen Datei übersprungen wird.
- **Pfad testen:** prüft einen Beispielpfad sofort gegen Ihre Ordner- und Musterregeln *(Hinweis: **Pfad testen** prüft nur Pfadmuster – es schaut nicht auf der Platte nach Markierungsdateien, `CACHEDIR.TAG`, Dateigrößen oder anderen Laufwerken)*.

**Typische Musterbeispiele:**

```text
# Build-Ausgaben und Abhängigkeitsordner überall unter der Quelle überspringen
**/node_modules
**/target
**/.venv

# Temporäre Dateien und Abbilder virtueller Maschinen überspringen
*.tmp
*.swp
$HOME/VMs/*.qcow2

# Alles in einem Ordner überspringen, außer einem bestimmten Unterordner
$HOME/Downloads/*
!$HOME/Downloads/Belege
```

### Wichtig: Die `!`-Ausnahmefalle

> **Warnung: `!` kann keine Dateien innerhalb eines bereits ausgeschlossenen übergeordneten Ordners wieder einschließen.**
>
> Sobald `restic` auf eine Regel trifft, die ein ganzes Verzeichnis ausschließt (egal ob in **Diese Ordner ausschließen** oder in den **Expertenregeln**), steigt es in dieses Verzeichnis überhaupt nicht mehr hinab. Jede spätere `!`-Ausnahme, die in dieses Verzeichnis zeigt, bleibt **wirkungslos**.

**Funktioniert NICHT** (weil `$HOME/Downloads` den Ordner selbst ausschließt, sodass restic nicht hineinschaut):

```text
$HOME/Downloads
!$HOME/Downloads/wichtig.pdf
```

**Funktioniert stattdessen** (entfernen Sie `$HOME/Downloads` aus **Diese Ordner ausschließen** und nutzen Sie `/*` in den **Expertenregeln**, um den *Inhalt* auszuschließen, sodass restic Ausnahmen darin noch prüft):

```text
$HOME/Downloads/*
!$HOME/Downloads/wichtig.pdf
```

Schreiben Sie eine `!`-Ausnahme, die durch eine frühere Regel blockiert wird (in den **Expertenregeln**, in **Diese Ordner ausschließen** oder durch **Papierkorb-Ordner ausschließen**), hebt Kestic die Zeile sofort mit einer Warnung hervor. Liegt die blockierende Regel in den **Expertenregeln**, bietet Kestic eine Ein-Klick-Korrektur (zum Beispiel **„`$HOME/Downloads/*`“ verwenden**); steht der Ordner in **Diese Ordner ausschließen**, entfernen Sie ihn dort und fügen Sie `ordner/*` oberhalb Ihrer `!`-Regel in die **Expertenregeln** ein.

### Automatische Regelprüfung und Ein-Klick-Korrekturen

Zusätzlich zu blockierten `!`-Ausnahmen erkennt die Regelprüfung von Kestic zwei weitere häufige Fehler (als Hinweis, ohne das Speichern zu blockieren) und zeigt sie sowohl in **Ausschluss-Regeln** als auch auf der Backup-Detailseite (mit **Ausschluss-Regeln überprüfen…**) an:

- **Fehlendes `$` vor `HOME/…`:** Einträge wie `HOME/Downloads` oder `!HOME/Downloads/datei` statt `$HOME/…` suchen nach einem wörtlichen Ordner namens `HOME`, nicht nach Ihrem persönlichen Ordner. Kestic markiert die Zeile und bietet per Klick **„`$HOME/…`“ verwenden** an.
- **Doppelte oder überflüssige Regeln:** Eine wiederholte Regel oder ein Unterordner, der bereits durch einen früheren Ordner, die Papierkorb-Vorlage oder eine vorherige Regel abgedeckt ist, wird hervorgehoben und lässt sich mit einem Klick über **Zeile entfernen** bereinigen.

Alle Einzelheiten zur Mustersyntax und zu Sonderfällen finden Sie in der [offiziellen restic-Dokumentation zum Ausschließen von Dateien](https://restic.readthedocs.io/en/stable/040_backup.html#excluding-files).
