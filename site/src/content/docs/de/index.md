---
title: Kestic-Handbuch
description: Benutzerhandbuch für Kestic – Konzepte, Schritt-für-Schritt-Anleitungen, Fehlerbehebung und häufige Fragen.
section: overview
order: 1
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic ist eine native KDE-Plasma-Desktop-Anwendung für verschlüsselte Backups mit [restic](https://restic.net/). Sie wählen aus, was gesichert wird und wohin – Kestic übernimmt Verschlüsselung, automatische Zeitpläne, die richtige Aufbewahrung älterer Stände und regelmäßige Prüfungen im Hintergrund. Erfahrene Nutzer können zudem jeden `restic`-Befehl direkt einsehen oder im Terminal ausführen.

**Wo fange ich an?**

- **Neu bei Backups?** Lesen Sie zuerst [Grundbegriffe](./explanation/concepts.md) und folgen Sie dann [Erstes Backup anlegen](./guides/first-backup.md).
- **Mit Backups vertraut, neu bei restic?** Überfliegen Sie [Grundbegriffe](./explanation/concepts.md) (besonders zu Snapshots, Passwörtern und dem Wiederherstellungs-Kit) und starten Sie mit [Erstes Backup anlegen](./guides/first-backup.md), [Ziele](./guides/destinations.md) und [Zeitplan und Aufbewahrung](./guides/schedule-and-retention.md).
- **Sie nutzen bereits restic?** Schauen Sie in die Übersicht [Sie kennen restic bereits?](./explanation/concepts.md#coming-from-restic) unter „Grundbegriffe“, um zu sehen, wo jede `restic`-Funktion in Kestic zu finden ist.

Dieses Handbuch gliedert sich in vier Bereiche – **Erklärung**, **Anleitungen**, **Fehlerbehebung** und **Referenz & FAQ** –, passend zum Navigationsmenü:

## Erklärung

- [Grundbegriffe](./explanation/concepts.md): Wie restic, Ziele, Repositories, Snapshots, Passwörter, das Wiederherstellungs-Kit und der Hintergrunddienst zusammenwirken – inklusive einer Übersicht für erfahrene restic-Nutzer.

## Anleitungen

- [Erstes Backup anlegen](./guides/first-backup.md): Von der Installation bis zum ersten verschlüsselten Backup, dem Wiederherstellungs-Kit und automatischen Aktualisierungen.
- [Dateien wiederherstellen](./guides/restore-files.md): Snapshots durchsuchen, nach Dateien suchen, Versionen vergleichen, Überschreibungen vorab prüfen und Dateien sicher zurückholen.
- [Auf neuen Computer umziehen & Wiederherstellungs-Kit](./guides/new-computer.md): Ein Wiederherstellungs-Kit sichern (auch auf einen USB-Stick), das Backup-Passwort ändern, Backups auf einem neuen Rechner übernehmen oder direkt mit `restic` wiederherstellen.
- [Ziele](./guides/destinations.md): Konkrete Beispiele zum Anlegen für externe Laufwerke, lokale Ordner, Heim- oder Server-Ziele (SFTP und REST) sowie Cloud-Speicher (S3 und weitere von restic unterstützte Dienste).
- [Ausschluss-Regeln](./guides/exclude-rules.md): Was Kestic standardmäßig überspringt, eingebaute Vorlagen und optionale eigene Muster (inklusive `!`-Ausnahmen) für erfahrene Nutzer.
- [Zeitplan und Aufbewahrung](./guides/schedule-and-retention.md): Automatische Zeitpläne, Pausieren, Laufbedingungen (Netzstrom oder WLAN), wie lange alte Snapshots aufbewahrt werden (Aufbewahrung), regelmäßige Wartung und Auswertung des Verlaufs.
- [Snapshots löschen](./guides/delete-snapshots.md): Bestimmte Snapshots endgültig löschen und Speicherplatz freigeben, ohne Ihre übrigen Backups zu gefährden.
- [Eigener Server mit eigenem Zertifikat](./guides/custom-certificate.md) *(für Fortgeschrittene – nur für selbst betriebene HTTPS-Server)*: Einem selbst signierten Zertifikat oder einer privaten Zertifizierungsstelle systemweit mit `update-ca-certificates` vertrauen.

## Fehlerbehebung

- [Fehlerbehebung](./troubleshooting/index.md): Leitfaden zu jeder Kestic-Fehlermeldung, häufigen Alltagsproblemen, lokaler Selbstdiagnose (**Diagnose exportieren…**) und datensparsamer Fehlermeldung.

## Referenz & FAQ

- [Bekannte Einschränkungen](./reference/known-limitations.md): Aktuelle Grenzen (einschließlich Zielen, die nur Anhängen erlauben) und wie sich zusätzliche restic-Optionen über die Shell-Umgebung nutzen lassen.
- [Häufige Fragen](./faq.md): Antworten zum Schließen des Fensters, übersprungenen Zeitplänen, dem Unterschied zwischen Entfernen und Löschen, Passwortspeicherung, Telemetrie und Datenschutz, Updates sowie der Nutzung von `restic` im Terminal.
