---
title: Dateien wiederherstellen
description: Snapshots durchsuchen, Versionen vergleichen, nach Dateinamen suchen, Überschreibungen vorab prüfen und Dateien sicher wiederherstellen.
section: guides
order: 21
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Mit Kestic holen Sie eine einzelne versehentlich gelöschte Datei, eine ältere Version eines Ordners oder ein komplettes Backup zurück – ohne Ihre aktuellen Dateien zu gefährden.

## Schnelle Rezepte: Was Sie anklicken

- **Eine gelöschte Datei zurückholen:** Öffnen Sie **Snapshots** → Backup auswählen → **Suche** nutzen (oder einen Snapshot *vor* dem Löschen wählen) → Datei auswählen → auf **Wiederherstellen…** klicken → Voreinstellung **In neuen Ordner** beibehalten → **Jetzt wiederherstellen** → **Ordner öffnen**.
- **Ältere Version eines Ordners zurückholen:** Öffnen Sie **Snapshots** → Backup auswählen → gewünschtes Datum wählen → zum Ordner navigieren und ihn auswählen → **Wiederherstellen…** → zuerst **In neuen Ordner** wählen, damit Sie die Dateien in Dolphin in Ruhe prüfen können, bevor Sie etwas ersetzen.

## Snapshots durchsuchen, vergleichen oder durchstöbern

1. Öffnen Sie **Snapshots** in der Navigationsleiste (oder springen Sie direkt aus einem Backup zu dessen Snapshots).
2. Wählen Sie ein Backup, um seine Snapshots nach Datum und Uhrzeit sortiert zu sehen.
   - **Durchsuchen:** Wählen Sie einen Snapshot, um durch seine Ordner zu navigieren und einzelne Dateien oder Ordner auszuwählen.
   - **Vergleichen:** Wählen Sie zwei Snapshots und klicken Sie auf **Vergleichen** (`restic diff`), um zu sehen, welche Dateien zwischen beiden Zeitpunkten hinzugekommen, geändert oder entfernt worden sind.
   - **Suche:** Nutzen Sie **Suche**, um eine Datei nach Namen oder Pfad (zum Beispiel `*.pdf`) über Snapshots hinweg zu finden, wenn Sie nicht sicher sind, welches Datum sie noch enthielt.
3. Klicken Sie auf **Wiederherstellen…**, sobald Sie die gewünschten Dateien, Ordner (oder den gesamten Snapshot) markiert haben.

## Ziel für die Wiederherstellung wählen

Unter **Wohin:** bietet Kestic zwei Ziele an:

- **In neuen Ordner (Standard und am sichersten):** Kestic legt einen frischen `Restored`-Ordner in Ihrem persönlichen Ordner an (zum Beispiel `~/Restored/<BackupName> <YYYY-MM-DD HH-MM>`) und stellt Ihre Dateien dort wieder her. **Keine Ihrer vorhandenen Dateien kann dabei überschrieben werden** – Sie können die Dateien in Dolphin prüfen und gezielt übernehmen, was Sie brauchen.
- **An ursprünglichen Ort (oder einen vorhandenen, nicht leeren Ordner über Auswählen…):** Legt Dateien direkt wieder an ihren ursprünglichen Ort. Stammt ein Snapshot von einem anderen Computer mit einem anderen Benutzernamen, passt Kestic Pfade aus dem alten persönlichen Ordner automatisch an Ihren aktuellen persönlichen Ordner an.
  - Zur Sicherheit verweigert Kestic das Wiederherstellen in ein eingerichtetes Kestic-Repository, in den eigenen Konfigurations- oder Verlaufsordner von Kestic sowie direkt auf Netzwerkfreigaben (etwa `smb://`-Ordner).

## Vorschau und Überschreibungs-Modi

Immer wenn Sie **An ursprünglichen Ort** oder in einen vorhandenen, nicht leeren Ordner wiederherstellen, führt Kestic vorab **zwingend** eine sichere **Vorschau** aus (einen Testlauf mit `restic restore --dry-run`), bevor auch nur eine Datei verändert wird.

Legen Sie unter **Vorhandene Dateien:** fest, wie Kestic mit bereits existierenden Dateien umgehen soll (Standard: **Nie überschreiben**):

| Modus | Was geschieht, wenn eine Datei am Ziel bereits existiert |
| --- | --- |
| **Nie überschreiben** *(Standard)* | Vorhandene Dateien bleiben unangetastet; nur fehlende Dateien werden wiederhergestellt. |
| **Wenn älter** | Überschreibt eine vorhandene Datei nur, wenn die Version im Snapshot neuer ist. |
| **Wenn verändert** | Überschreibt eine vorhandene Datei, wenn sich ihr Inhalt oder Dateimerkmale (wie Änderungsdatum oder Rechte) vom Snapshot unterscheiden. |
| **Immer** | Überschreibt jede passende vorhandene Datei mit der Version aus dem Snapshot. |

Die Vorschau zeigt Anzahlen und eine filterbare **Liste** der Dateien, gruppiert in **Neu**, **Überschrieben**, **Nicht überschrieben** und **Unverändert**. Würde mindestens eine Datei überschrieben, blendet Kestic eine deutliche Warnung ein, hebt standardmäßig **Abbrechen** hervor (sodass versehentliches Drücken der Eingabetaste nichts überschreibt) und benennt den Bestätigungsknopf von **Jetzt wiederherstellen** in **Überschreiben und wiederherstellen** um.

## Fortschritt verfolgen und wiederhergestellte Dateien öffnen

Während eine Wiederherstellung läuft – und nach ihrem Abschluss – zeigt Kestic den Fortschritt und den genauen Zielordner an drei Stellen:

1. **Hinweisbanner oben im Fenster:** Zeigt den laufenden Fortschritt, den Zielordner-Pfad, während des Laufs **Abbrechen** und nach dem Abschluss **Ordner öffnen**.
2. **KDE-Plasma-Fortschrittsanzeige:** Zeigt die laufende Wiederherstellung samt Zielordner im Benachrichtigungsbereich von Plasma (inklusive Abbrechen-Knopf).
3. **Verlauf → Laufdetails:** Der Reiter **Ergebnis** hält Zielordner, Backup, Ziel und Ausgang fest – auch schon während der Lauf noch arbeitet.

## Snapshot als Ordner einhängen (Dolphin)

Wenn Sie Dateien direkt in **Dolphin** ansehen oder kopieren möchten, ohne erst einen ganzen Ordner wiederherzustellen, können Sie einen Snapshot über `restic mount` schreibgeschützt als Ordner einhängen (erfordert `fuse3`):

1. Öffnen Sie **Snapshots**, wählen Sie einen Snapshot (oder öffnen Sie ihn zum Durchsuchen) und wählen Sie im Menü bzw. in der Werkzeugleiste **Als Ordner einhängen…**.
2. Nach dem Einhängen klicken Sie im Hinweisbanner auf **Ordner öffnen** oder in der Werkzeugleiste bzw. im Menü auf **Im Ordner öffnen**, um den Snapshot-Ordner schreibgeschützt in Dolphin zu öffnen.
3. Klicken Sie danach im Banner oder im **Systemabschnitt** auf **Aushängen**. Falls Dolphin oder ein Terminal noch auf Dateien im eingehängten Ordner zugreift, fragt Kestic nach **Aushängen erzwingen**.

## Weitere Snapshots (nicht zugeordnet)

Enthält ein Ziel Snapshots, die außerhalb von Kestic angelegt wurden (etwa direkt mit `restic`) oder deren Backup auf diesem Computer nicht mehr eingerichtet ist, führt Kestic sie unter **Weitere Snapshots** auf. Sie können sie jederzeit durchsuchen, einhängen, vergleichen und daraus wiederherstellen; Kestic belässt sie schreibgeschützt, sofern Sie keine Bereinigung nicht zugeordneter Snapshots aktivieren.

Für fortgeschrittene Optionen auf der Befehlszeile siehe die [offizielle restic-Dokumentation zur Wiederherstellung](https://restic.readthedocs.io/en/stable/050_restore.html) und [Shell-Umgebung kopieren](./new-computer.md#terminal-use-alongside-kestic).
