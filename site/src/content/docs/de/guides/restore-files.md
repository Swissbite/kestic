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

- **Eine gelöschte Datei zurückholen:** Öffnen Sie **Snapshots** → Backup auswählen → **Suche** nutzen (oder einen Snapshot *vor* dem Löschen wählen) → Datei auswählen → auf **Wiederherstellen…** klicken (in einer **Suche**-Trefferzeile oder im Kontextmenü eines Snapshots; beim **Durchsuchen** heißt die Schaltfläche **Auswahl wiederherstellen…** bzw. **Alles wiederherstellen…**, wenn alles markiert ist) → Voreinstellung **In neuen Ordner** beibehalten → **Jetzt wiederherstellen** → **Ordner öffnen**.
- **Ältere Version eines Ordners zurückholen:** Öffnen Sie **Snapshots** → Backup auswählen → gewünschtes Datum wählen → zum Ordner navigieren und ihn auswählen → **Auswahl wiederherstellen…** → zuerst **In neuen Ordner** wählen, damit Sie die Dateien in Dolphin in Ruhe prüfen können, bevor Sie etwas ersetzen.

## Snapshots durchsuchen, nach Dateien suchen oder vergleichen

1. Öffnen Sie **Snapshots** in der Navigationsleiste (oder springen Sie direkt aus einem Backup zu dessen Snapshots).
2. Wählen Sie ein Backup, um seine Snapshots nach Datum und Uhrzeit sortiert zu sehen.
   - **Durchsuchen:** Wählen Sie einen Snapshot, um Ordner für Ordner durch seinen Inhalt zu navigieren und einzelne Dateien oder Ordner auszuwählen.
   - **Vergleichen:** Wählen Sie zwei Snapshots und klicken Sie auf **Vergleichen…** (`restic diff`), um zu sehen, welche Dateien zwischen beiden Zeitpunkten hinzugekommen, geändert oder entfernt worden sind.
   - **Suche:** Geben Sie im Suchfeld **Datei oder Ordner suchen** einen Namen oder Namensteil (zum Beispiel `.pdf` oder `Bericht`) ein, um in der Ansicht **Suche** über alle Snapshots hinweg die passende Version zu finden *(die Suche prüft wörtlichen Text, keine Platzhalter wie `*`)*.
3. Klicken Sie beim **Durchsuchen** auf **Auswahl wiederherstellen…** (oder **Alles wiederherstellen…**, wenn der gesamte Snapshot ausgewählt ist). In **Suche**-Trefferzeilen und im Kontextmenü eines Snapshots heißt der Punkt **Wiederherstellen…**.

## Ordner für die Wiederherstellung wählen

Unter **Wohin:** bietet Kestic zwei Optionen an:

- **In neuen Ordner** *(Standard und am sichersten)*: Kestic legt einen frischen `Restored`-Ordner in Ihrem persönlichen Ordner an (zum Beispiel `~/Restored/<BackupName> <YYYY-MM-DD HH-MM>`) und stellt Ihre Dateien dort wieder her. **Keine Ihrer vorhandenen Dateien kann dabei überschrieben werden** – Sie können die Dateien in Dolphin prüfen und gezielt übernehmen, was Sie brauchen. Wenn Sie über **Wählen…** einen bereits vorhandenen, nicht leeren Ordner auswählen, wechselt diese obere Option automatisch zu **In einen Ordner**, blendet **Vorhandene Dateien:** ein und führt vorab die **Vorschau** aus.
- **An ursprünglichen Ort:** Legt Dateien direkt wieder an ihren ursprünglichen Ort. Stammt ein Snapshot von einem anderen Computer mit einem anderen Benutzernamen, passt Kestic Pfade aus dem alten persönlichen Ordner automatisch an Ihren aktuellen persönlichen Ordner an.
  - Zur Sicherheit verweigert Kestic das Wiederherstellen in ein angelegtes Kestic-Repository, in den eigenen Konfigurations- oder Verlaufsordner von Kestic sowie direkt auf Netzwerkfreigaben (etwa `smb://`-Ordner).

## Vorschau und Überschreibungs-Modi

Immer wenn Sie **An ursprünglichen Ort** oder in einen vorhandenen, nicht leeren Ordner wiederherstellen, führt Kestic vorab **zwingend** eine sichere **Vorschau** aus (einen Testlauf mit `restic restore --dry-run`), bevor auch nur eine Datei verändert wird.

Legen Sie unter **Vorhandene Dateien:** fest, wie Kestic mit bereits existierenden Dateien umgehen soll (Standard: **Nie überschreiben**):

| Modus | Was geschieht, wenn eine Datei an diesem Ort bereits existiert |
| --- | --- |
| **Nie überschreiben** *(Standard)* | Vorhandene Dateien bleiben unangetastet; nur fehlende Dateien werden wiederhergestellt. |
| **Wenn älter** | Überschreibt eine vorhandene Datei nur, wenn die Version im Snapshot neuer ist. |
| **Wenn verändert** | Überschreibt eine vorhandene Datei, wenn sich ihr Inhalt oder Dateimerkmale (wie Änderungsdatum oder Rechte) vom Snapshot unterscheiden. |
| **Immer** | Überschreibt jede passende vorhandene Datei mit der Version aus dem Snapshot. |

Die Vorschau zeigt Anzahlen und eine filterbare **Liste** der Dateien, gruppiert in **Neu**, **Überschrieben**, **Nicht überschrieben** und **Unverändert**. Würde mindestens eine Datei überschrieben, blendet Kestic eine deutliche Warnung ein, hebt standardmäßig **Abbrechen** hervor (sodass versehentliches Drücken der Eingabetaste nichts überschreibt) und benennt den Bestätigungsknopf von **Jetzt wiederherstellen** in **Überschreiben und wiederherstellen** um.

## Fortschritt verfolgen und wiederhergestellte Dateien öffnen

Während eine Wiederherstellung läuft – und nach ihrem Abschluss – zeigt Kestic den Fortschritt und den genauen Wiederherstellungsordner an drei Stellen:

1. **Hinweisbanner oben im Fenster:** Zeigt den laufenden Fortschritt, bei Dateifehlern während der Wiederherstellung direkt eine laufende Fehlerzahl (`· 1 Fehler` / `· N Fehler`), den Pfad des Wiederherstellungsordners, während des Laufs **Abbrechen** und nach dem Abschluss **Ordner öffnen**.
2. **KDE-Plasma-Fortschrittsanzeige & Systemabschnitt:** Zeigt die laufende Wiederherstellung samt Wiederherstellungsordner und eventueller Fehlerzahl im Benachrichtigungsbereich von Plasma (inklusive Abbrechen-Knopf) sowie im Systemabschnitt.
3. **Verlauf → Laufdetails:** Der Reiter **Ergebnis** hält Wiederherstellungsordner, Backup, Ziel und Ausgang fest – auch schon während der Lauf noch arbeitet.

## Snapshot als Ordner einhängen (Dolphin)

Wenn Sie Dateien direkt in **Dolphin** ansehen oder kopieren möchten, ohne erst einen ganzen Ordner wiederherzustellen, können Sie einen Snapshot über `restic mount` schreibgeschützt als Ordner einhängen (erfordert `fuse3`):

1. Öffnen Sie **Snapshots**, wählen Sie einen Snapshot (oder öffnen Sie ihn zum **Durchsuchen**) und wählen Sie im Menü `⋮` bzw. im Kontextmenü **Als Ordner einhängen…**.
2. Sobald der Snapshot eingehängt ist, erscheint **Im Ordner öffnen** direkt in der Werkzeugleiste (sowie im Menü) – und im Hinweisbanner oben können Sie ebenfalls auf **Ordner öffnen** klicken, um den Snapshot-Ordner schreibgeschützt in Dolphin zu öffnen.
3. Klicken Sie danach im Banner oder im **Systemabschnitt** auf **Aushängen**. Falls Dolphin oder ein Terminal noch auf Dateien im eingehängten Ordner zugreift, fragt Kestic nach **Aushängen erzwingen**.

## Weitere Snapshots (nicht zugeordnet)

Enthält ein Ziel Snapshots, die außerhalb von Kestic angelegt wurden (etwa direkt mit `restic`) oder deren Backup auf diesem Computer nicht mehr angelegt ist, führt Kestic sie unter **Weitere Snapshots** auf. Sie können sie jederzeit durchsuchen, einhängen, vergleichen und daraus wiederherstellen; Kestic belässt sie schreibgeschützt, sofern Sie keine Bereinigung nicht zugeordneter Snapshots aktivieren.

Für fortgeschrittene Optionen auf der Befehlszeile siehe die [offizielle restic-Dokumentation zur Wiederherstellung](https://restic.readthedocs.io/en/stable/050_restore.html) und [Shell-Umgebung kopieren](./new-computer.md#terminal-use-alongside-kestic).
