---
title: Bekannte Einschränkungen
description: Aktuelle Einschränkungen in Kestic, einschließlich Zielen, die nur Anhängen erlauben, sowie der Nutzung zusätzlicher restic-Optionen über die Shell-Umgebung.
section: reference
order: 40
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic möchte alltägliche Backups, Wiederherstellungen und die Schlüsselpflege einfach und sicher gestalten und hält gleichzeitig die volle Leistungsfähigkeit von `restic` einen Klick entfernt. In der aktuellen Version von Kestic gelten einige bewusste Grenzen:

> Fehlt Ihnen eine restic-Option, auf die Sie angewiesen sind? Kestic bietet dafür möglicherweise noch kein eigenes Eingabefeld – Sie können den Befehl jederzeit über **Shell-Umgebung kopieren** bei Ihrem Ziel ausführen oder auf [GitHub](https://github.com/Swissbite/kestic/issues) einen Funktionswunsch melden.

<h2 id="append-only-destinations">Ziele, die nur Anhängen erlauben (append-only / unveränderlich)</h2>

Ziele im **Append-only**-Modus (unveränderliche Speicher, die zwar neue Backups erlauben, das Löschen älterer Daten aber verbieten) werden in der aktuellen Version von Kestic **nicht unterstützt**.

Da Kestic für Aufbewahrung und Wartung automatisch `restic forget` und `restic prune` ausführt, um veraltete Snapshots zu entfernen und Speicherplatz freizugeben, lehnt ein Append-only-Server diese Löschaufrufe ab (meist mit HTTP 403), und Kestic meldet, dass das Ziel nur Anhängen erlaubt (`append_only`). Auch ein Wechsel des Backup-Passworts (**Repo-Passwort ändern…**) kann auf einem solchen Server den alten Schlüssel nicht entfernen. Verbinden Sie ein bestehendes Append-only-Repository mit einem Wiederherstellungs-Kit, schaltet Kestic auf Nur-Lese-Zugriff zurück, sodass Sie Dateien weiterhin wiederherstellen können.

## Eigene CA- und Client-Zertifikate pro Ziel

HTTPS-`rest-server`-Ziele nutzen den Zertifikatsspeicher Ihres Betriebssystems. Eigene Felder pro Ziel für CA-Zertifikate oder Client-Zertifikate sind in Kestic derzeit nicht vorhanden; richten Sie private Zertifizierungsstellen systemweit gemäß [Eigener Server mit eigenem Zertifikat](../guides/custom-certificate.md) ein.

## Wiederherstellungs-Kit drucken

Kestic zeigt Ihr Wiederherstellungs-Kit am Bildschirm an und speichert es direkt als Datei (**Als Datei speichern…**) oder auf einem entfernbaren USB-Laufwerk mit Leseprüfung (**Auf Wechselmedium speichern…**). Direktes Drucken aus Kestic heraus ist für eine spätere Ausgabe geplant – öffnen Sie in der Zwischenzeit die gespeicherte Datei und drucken Sie sie aus Ihrem Texteditor oder Dateimanager heraus.

## Unerwartetes Beenden des Hintergrunddienstes

Beim regulären wie auch beim unerwarteten Beenden des Hintergrunddienstes erhalten laufende `restic`-Prozesse ein Beendigungssignal (`SIGTERM`), damit die Kindprozesse anhalten, Repository-Sperren möglichst freigeben und unbenutzte Einhängepunkte schließen. Ein `restic`-Prozess, der an einer Systemressource hängt, das Beendigungssignal ignoriert oder einen noch von einer anderen Anwendung genutzten Einhängepunkt offen hält, lässt sich auf diesem Weg nicht beenden; schließen Sie in diesem Fall die zugreifende Anwendung und beenden Sie den noch laufenden `restic`-Prozess (oder warten Sie sein Ende ab), bevor Sie eine verbleibende verwaiste lokale Sperre in Kestic aufheben (solange ein lokaler Prozess die Sperre noch hält, verweigert Kestic das Entsperren).
