---
title: Snapshots löschen
description: Bestimmte Snapshots endgültig löschen und Speicherplatz freigeben, ohne verbleibende Backups zu gefährden.
section: guides
order: 26
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Im normalen Betrieb entfernt die automatische [Aufbewahrung](./schedule-and-retention.md#retention) ältere Snapshots selbstständig. Nutzen Sie das manuelle Löschen von Snapshots, wenn Sie einzelne Snapshots sofort entfernen möchten – etwa nachdem versehentlich eine riesige Videoaufnahme oder ein temporäres Abbild gesichert wurde.

> **Möchten Sie ein Backup nur beenden, ohne gespeicherte Daten zu vernichten?** Siehe [Worin liegt der Unterschied zwischen dem Entfernen eines Backups und dem Löschen von Snapshots?](../faq.md#what-is-the-difference-between-removing-a-backup-and-deleting-snapshots).

## Bestimmte Snapshots in Kestic löschen

1. Öffnen Sie **Snapshots** und wählen Sie Ihr Backup aus.
2. Wählen Sie, was gelöscht werden soll:
   - **Ein Snapshot:** Öffnen Sie das Menü dieses Snapshots und wählen Sie **Snapshot löschen…**.
   - **Mehrere Snapshots:** Klicken Sie in der Werkzeugleiste auf **Löschen…**, wählen Sie die zu löschenden Snapshots (auf demselben Ziel) und fahren Sie fort.
3. Warten Sie, bis die Vorschau abgeschlossen ist (**Freizugebender Speicherplatz wird berechnet…**). Der Bestätigungsdialog zeigt:
   - die genauen Snapshots, die entfernt werden,
   - das Feld **Geschätzter freigegebener Platz**,
   - eine deutliche Warnung, falls damit **alle** verbleibenden Snapshots dieses Backups gelöscht würden, sowie
   - die Schaltfläche **Befehl anzeigen**, damit Sie die genauen `restic`-Befehle vorab prüfen können.
4. Klicken Sie zur Bestätigung auf **Endgültig löschen** (**Abbrechen** ist standardmäßig vorausgewählt, sodass Sie nicht versehentlich bestätigen).

Im Hintergrund entfernt Kestic die ausgewählten Snapshots (`restic forget`) und räumt nicht mehr benötigte Datenblöcke auf (`restic prune`), um Speicherplatz auf Ihrem Ziel freizugeben.

Das Löschen eines Snapshots beschädigt niemals andere Snapshots – `restic` behält jeden Datenblock, den verbleibende Snapshots noch benötigen.

## Welche Snapshots Kestic löschen darf

Standardmäßig löscht Kestic nur Daten-Snapshots, die Kestic für ein auf **diesem** Computer angelegtes Backup erstellt oder übernommen hat (markiert mit `kestic:<backup-id>`). Nicht zugeordnete Snapshots, Backups fremder Computer und Metadaten-Snapshots (`kestic-meta:*`) bleiben unangetastet.

Wenn Kestic auch diese übrigen Snapshots auf einem Ziel bereinigen soll:

- **Automatische Bereinigung nicht zugeordneter Snapshots:** Öffnen Sie **Ziele → `<Ziel>` → Wartungszeitplan bearbeiten**, aktivieren Sie unter **Nicht zugeordnete Snapshots** den Schalter **Automatische Aufbewahrung** (*Auch nicht zugeordnete Snapshots bereinigen*), wählen Sie eine Aufbewahrungsregel und filtern Sie optional nach Tag.
- **Geführtes Aufräumen fremder Snapshots:** Öffnen Sie beim Ziel den Dialog **Fremde Snapshots aufräumen**, wählen Sie fremde Kestic-Backups oder verwaiste Metadaten-Snapshots, klicken Sie auf **Vorschau** und prüfen Sie den freiwerdenden Speicherplatz (`restic forget --dry-run`), bevor Sie mit **Fremde Snapshots löschen** bestätigen.

Um einen einzelnen nicht zugeordneten oder externen Snapshot manuell im Terminal zu löschen, nutzen Sie [Shell-Umgebung kopieren](./new-computer.md#terminal-use-alongside-kestic) und führen Sie aus:

```bash
restic forget <snapshot-id> --prune
```
