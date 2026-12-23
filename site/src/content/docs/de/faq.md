---
title: Häufige Fragen
description: Antworten auf häufige Fragen zu Kestic, dem Schließen des Fensters, übersprungenen Läufen, dem Unterschied zwischen Entfernen und Löschen, Passwörtern, Telemetrie und Datenschutz, Updates sowie restic im Terminal.
section: faq
order: 50
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

## Was passiert, wenn ich das Kestic-Fenster schließe?

Ihre Backups laufen weiter. Das Schließen des Kestic-Hauptfensters (`×`, `Ctrl+W` oder `Ctrl+Q`) schließt nur das Fenster selbst; der **Hintergrunddienst** von Kestic (`kestic daemon`) führt geplante Backups, Wiederholungen und Wartung im Hintergrund weiter aus und bleibt über den **Systemabschnitt** (neben der Uhr) erreichbar – ein Linksklick auf das Symbol im **Systemabschnitt** blendet das Hauptfenster jederzeit ein oder aus. Um den Hintergrunddienst vollständig zu beenden, klicken Sie mit der rechten Maustaste auf das Symbol im **Systemabschnitt** und wählen **Kestic beenden…**.

## Warum ist mein geplantes Backup nicht gelaufen?

Schauen Sie auf die Karte in der **Übersicht** von Kestic – sie erklärt immer, warum ein fälliges Backup wartet. Häufige Gründe sind:

- Ihr Laptop lief im **Akkubetrieb**, während **Nur am Netzstrom** aktiv ist (Voreinstellung).
- Ihr externes USB-Laufwerk war nicht eingesteckt (oder in Dolphin noch nicht geöffnet/eingehängt). Solange ein externes USB-Laufwerk getrennt ist, bleibt Kestic ruhig (**Laufwerk nicht eingesteckt**) und markiert das Backup nie als **überfällig**; bei geplanten Backups (außer **Nur manuell**) erinnert Kestic standardmäßig nach **14 Tagen** sanft daran (höchstens einmal alle **7 Tage**; anpassbar von `1` bis `365` Tagen unter **Backup → Zeitplan → Überwachung → Nicht angeschlossenes Laufwerk:**).
- Bei einem Netzwerkziel bestand keine Internetverbindung, die Verbindung war getaktet oder nicht mit einem erlaubten WLAN-Netzwerk verbunden.
- Zeitpläne waren **pausiert**, oder der Computer war zum geplanten Zeitpunkt im Ruhezustand bzw. ausgeschaltet.

Sobald die Bedingungen wieder erfüllt sind, holt Kestic den Lauf automatisch nach – oder Sie klicken auf **Jetzt sichern** (und **Trotzdem ausführen**, falls eine Laufbedingung blockiert).

<h2 id="what-is-the-difference-between-removing-a-backup-and-deleting-snapshots">Worin liegt der Unterschied zwischen dem Entfernen eines Backups und dem Löschen von Snapshots?</h2>

- **Aus Kestic entfernen…** (oder **Ziel entfernen…**) entfernt nur den lokalen Eintrag und den automatischen Zeitplan in Kestic auf diesem Computer. Dabei werden **niemals** Dateien oder Snapshots auf Ihrem Backup-Laufwerk, Server oder Cloud-Ziel gelöscht.
- **Löschen… / Snapshot löschen… → Endgültig löschen** unter **Snapshots** löscht die ausgewählten Snapshot-Versionen dauerhaft aus dem Repository (`restic forget` + `restic prune`), nachdem eine Vorschau der betroffenen Snapshots und des geschätzten freiwerdenden Speicherplatzes gezeigt wurde – dies lässt sich nicht rückgängig machen. Einzelheiten finden Sie unter [Snapshots löschen](./guides/delete-snapshots.md).

## Entfernen geänderte Ausschluss-Regeln Dateien aus vorhandenen Snapshots?

Nein. Änderungen an **Ausschluss-Regeln** wirken sich nur auf **künftige Backups** aus – bereits bestehende Snapshots in Ihrem Repository bleiben unverändert. Neu ausgeschlossene Dateien verschwinden erst, wenn ältere Snapshots über Ihre [Aufbewahrung](./guides/schedule-and-retention.md) herausfallen oder wenn Sie bestimmte Snapshots unter **Snapshots** löschen (siehe [Snapshots löschen](./guides/delete-snapshots.md)).

Wenn Sie neu ausgeschlossene Pfade sofort aus vorhandenen Snapshots entfernen möchten, öffnen Sie **Ziele → `⋮` → Shell-Umgebung kopieren** und führen Sie im Terminal `restic rewrite` mit `--tag kestic:<backup-id>` (oder bestimmten Snapshot-IDs) sowie `--exclude` oder `--exclude-file` aus (nur Musterausschlüsse; zuerst mit `--dry-run` prüfen, dann `--forget` und anschließend `restic prune` ausführen, um Speicherplatz freizugeben).

## Speichert Kestic meine Passwörter im Klartext?

Nein. Ihr **Backup-Passwort** und alle Server- oder Cloud-Zugangsdaten (wie REST-Passwörter, S3-Schlüssel oder eigene Server-Geheimnisse) liegen ausschließlich in Ihrem Desktop-**Passwortspeicher** (KWallet / Secret Service von KDE). Sie werden niemals in die Einstellungsdatei (`config.toml`), in Laufprotokolle, Befehle oder Diagnoseberichte von Kestic geschrieben.

## Kann ich restic direkt auf der Befehlszeile nutzen?

Ja – auf zwei Arten:

- **Neben Kestic:** Öffnen Sie **Ziele → `⋮` → Shell-Umgebung kopieren** und fügen Sie die Zeilen in ein frisches Terminal ein. Kestic bereitet eine `unset -v`-Zeile sowie `export RESTIC_REPOSITORY=…`, `export RESTIC_PASSWORD_COMMAND='kestic secret get <id>'` und die Backend-Variablen vor, sodass Ihr Passwort nie im Klartext eingefügt wird. Mit `kestic --help` oder `man kestic` sehen Sie außerdem die Befehlszeilen-Optionen von Kestic.
- **Ohne Kestic (Wiederherstellung im Notfall, direkt mit `restic`):** Installieren Sie reines `restic` auf einem beliebigen Rechner und entsperren Sie Ihr Repository direkt mit der **Wiederherstellungs-Passphrase** aus Ihrem offline gesicherten [Wiederherstellungs-Kit](./guides/new-computer.md#emergency-access-without-kestic).

## Können mehrere Backups dasselbe Ziel nutzen?

Ja. Jedes Backup markiert seine Snapshots intern (`kestic:<backup-id>`), sodass Aufbewahrung (`forget`) und Wiederherstellungsansichten den Verlauf jedes Backups getrennt halten – während identische Dateien über mehrere Backups hinweg weiterhin nur einmal gespeichert werden (Deduplizierung), um Platz zu sparen.

## Warum benötigt Kestic restic 0.18.0 oder neuer?

Kestic stützt sich auf verlässliche Fehlerberichte und maschinenlesbare Statusausgaben, die bis einschließlich restic 0.18.0 hinzugekommen sind (insbesondere strukturierte JSON-Ausgaben wie `exit_error`, `check --json`, `tag --json` sowie aktualisierte Exit-Codes). Falls Ihr Linux-System eine ältere restic-Version mitbringt, öffnen Sie **☰ → Kestic einrichten…**, klicken Sie auf **restic-Quelle ändern…**, wählen Sie **Von Kestic verwaltet** und bestätigen Sie mit **Übernehmen**, damit Kestic automatisch eine geprüfte offizielle restic-Ausgabe herunterlädt.

## Erfasst Kestic Telemetrie oder sendet Daten ins Internet?

Nein. Kestic erfasst **keine** Telemetrie, Nutzungsstatistiken oder automatischen Absturzberichte.

Kestic baut nur dann Netzwerkverbindungen auf, wenn Sie sie ausdrücklich anlegen oder anstoßen:

- **Ihre angelegten Ziele:** Backups, Wiederherstellungen, Snapshot-Abfragen, Verbindungstests und Wartung kommunizieren direkt mit den von Ihnen konfigurierten entfernten Zielen (sofern vorhanden).
- **GitHub (nur auf ausdrückliche Aktion):** Kestic kontaktiert GitHub nur, wenn Sie ausdrücklich ein von Kestic verwaltetes `restic`-Release herunterladen oder aktualisieren oder wenn Sie das Online-Handbuch im Browser öffnen, falls das Offline-Handbuch nicht installiert ist.
- **Programm-Updates:** Kestic sucht niemals selbstständig nach App-Updates. Paket-Aktualisierungen kommen ausschließlich über Ihre regulären Linux-`apt`-Updates oder **KDE Discover**, sofern Sie bei der `.deb`-Installation das signierte APT-Repository von Kestic aktiviert haben.

<h2 id="how-do-i-keep-kestic-up-to-date">Wie halte ich Kestic aktuell?</h2>

Bei der Installation des `.deb`-Pakets von Kestic bietet der Installer an, die offizielle signierte Update-Quelle von Kestic (APT-Repository unter `https://swissbite.github.io/kestic/apt`) zu aktivieren. Ist sie aktiv, erscheinen neue Kestic-Updates automatisch in **KDE Discover** und bei Ihren regulären System-Updates (`apt upgrade`) – Kestic selbst kontaktiert von sich aus keinen Server und erfasst keine Nutzungsdaten. Sie können diese Update-Quelle jederzeit im Terminal mit `sudo dpkg-reconfigure kestic` ein- oder ausschalten.

## Fehlt Ihnen eine restic-Option, auf die Sie angewiesen sind?

Kestic hält die alltäglichen Abläufe schlank und lässt gleichzeitig das volle `restic`-Werkzeug griffbereit. Über **Shell-Umgebung kopieren** können Sie jederzeit jeden zusätzlichen `restic`-Befehl oder jedes Flag ausführen oder auf [GitHub Issues](https://github.com/Swissbite/kestic/issues) einen Funktionswunsch melden.
