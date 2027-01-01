---
title: Grundbegriffe
description: Wie restic, Ziele, Repositories, Snapshots, Schlüssel, das Wiederherstellungs-Kit und der Hintergrunddienst in Kestic zusammenwirken.
section: explanation
order: 10
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Wenn Sie ein paar Grundbausteine kennen, verhält sich alles in Kestic nachvollziehbar – ganz gleich, ob dies Ihr allererstes Backup-Programm ist oder ob Sie `restic` schon seit Jahren im Terminal nutzen.

## restic

Kestic bindet Ihre Dateien nicht an ein eigenes, geschlossenes Format. Jede Sicherung, Wiederherstellung, Prüfung und Bereinigung führt **[restic](https://restic.net/)** aus – ein bewährtes Open-Source-Programm, das Ihre Dateien verschlüsselt, identische Daten nur einmal speichert (Deduplizierung) und Ihre Daten auf Fehler prüft. Da Ihre Backups reguläre restic-Repositories sind, bleiben Ihre Daten jederzeit unabhängig von Kestic nutzbar.

Kestic benötigt restic **0.18.0 oder neuer**. Sie können das bereits auf Ihrem System installierte restic verwenden, die offizielle Ausgabe von Kestic herunterladen und prüfen lassen (**Von Kestic verwaltet**) oder unter **Kestic einrichten…** einen eigenen Pfad zu restic angeben. Technische Einzelheiten zur Funktionsweise finden Sie in der [offiziellen restic-Dokumentation](https://restic.readthedocs.io/en/stable/).

## Ziel und Repository

In Kestic ist ein **Ziel** der Speicherort, an dem Ihre Backups liegen – etwa ein externes USB-Laufwerk, ein Heimserver (NAS) oder entfernter Server (über SSH/SFTP oder `rest-server`) oder ein Cloud-Speicher (wie Amazon S3 oder Backblaze B2). In diesem Ziel liegt ein **Repository**: ein verschlüsselter Speicherbereich für Ihre gesicherten Daten und Snapshots.

**Wo sind Backups am besten aufgehoben?** Verlassen Sie sich nie allein auf einen Ordner auf derselben internen Festplatte wie Ihre Dateien – fällt diese Platte aus oder wird der Rechner gestohlen, sind sowohl Ihre Daten als auch Ihre Backups verloren. Eine bewährte Leitlinie ist die **3-2-1-Regel**: Bewahren Sie **3** Kopien Ihrer Daten auf (das Original plus zwei Backups), auf **2** verschiedenen Speichermedien (zum Beispiel Ihrer internen SSD und einem externen USB-Laufwerk), und mindestens **1** Kopie außer Haus (etwa auf einem entfernten Server, im Cloud-Speicher oder auf einem Laufwerk an einem anderen Ort).

Mehrere Backups in Kestic können dasselbe Ziel nutzen. Jedes Backup kennzeichnet seine eigenen Snapshots im Hintergrund mit einer eigenen Markierung, sodass Aufbewahrungsregeln und Snapshot-Listen sauber getrennt bleiben – gleichzeitig teilen sich identische Dateien über mehrere Backups hinweg den Speicherplatz.

## Snapshot

Ein **Snapshot** ist ein zeitlicher Schnappschuss Ihrer ausgewählten **Quellen** in dem Moment, in dem ein Backup-Lauf abgeschlossen wurde.

Falls Sie klassische „Voll- und Differenz-Backups“ kennen, arbeitet restic noch geschickter: Es zerlegt Dateien in kleine Blöcke und speichert jeden eindeutigen Block nur ein einziges Mal (**Deduplizierung**). Jeder Snapshot sieht beim Durchsuchen oder Wiederherstellen wie eine vollständige Sicherung aus, doch stündliche, tägliche, wöchentliche und monatliche Snapshots belegen nur für tatsächlich geänderte Daten zusätzlichen Platz. Und weil restic für jeden Block verfolgt, welche Snapshots ihn noch brauchen (statt Backups aneinanderzuketten), können Sie jeden beliebigen Snapshot löschen – selbst den ältesten –, ohne neuere zu beschädigen.

## Schlüssel, Passwörter und das Wiederherstellungs-Kit

Jedes restic-Repository wird verschlüsselt – also unlesbar gemacht, sodass niemand ohne Ihr Passwort auf Ihre Dateien zugreifen kann –, noch bevor ein einziges Byte Ihren Computer verlässt (siehe [restic-Verschlüsselungsdesign](https://restic.readthedocs.io/en/stable/070_encryption.html)). Den internen Hauptschlüssel des Repositories entsperren ein oder mehrere **Schlüssel**, jeweils geschützt durch ein eigenes Passwort:

- **Backup-Passwort**: Wird in Ihrem **Passwortspeicher** (dem eingebauten Passwortdienst von KDE, KWallet / Secret Service) gesichert, damit der Hintergrunddienst geplante Backups automatisch ausführen kann, ohne jedes Mal nachzufragen.
- **Wiederherstellungs-Kit** (Ihr Ersatzschlüssel): Ein eigener, unabhängiger Schlüssel im Repository mit einer eigenen **Wiederherstellungs-Passphrase**. Sie speichern ihn als Datei – zum Beispiel auf einem USB-Stick, in einem Passwort-Manager oder ausgedruckt auf Papier – und verwahren ihn außerhalb dieses Computers.

Stellen Sie sich das **Wiederherstellungs-Kit** wie einen Ersatz-Hausschlüssel bei einer Vertrauensperson vor. Ihr alltägliches **Backup-Passwort** liegt in KWallet auf diesem Computer. Wird Ihr Laptop gestohlen, beschädigt oder fällt seine Festplatte aus, verschwindet auch das gespeicherte Passwort mit ihm. Mit Ihrem **Wiederherstellungs-Kit** öffnen Sie das Repository auf einem neuen Computer jederzeit – entweder über die Anleitung [Auf neuen Computer umziehen & Wiederherstellungs-Kit](../guides/new-computer.md) in Kestic oder direkt mit dem Terminalbefehl `restic`. Über **Wiederherstellungs-Kit prüfen…** können Sie jederzeit zerstörungsfrei testen, ob Ihr aufbewahrtes Kit die Backups noch öffnet (ohne die Passphrase zu speichern), und unter **Kestic einrichten…** auf Wunsch eine Erinnerung **Alle 6 Monate** oder **Alle 12 Monate** aktivieren (mit **Später** für **30 Tage** verschiebbar).

> **Wichtig: Bewahren Sie Ihr Wiederherstellungs-Kit und etwaige Server- oder Cloud-Zugangsdaten sicher auf.**
>
> - Wenn Sie **beides** verlieren – sowohl Ihr **Backup-Passwort** als auch Ihr **Wiederherstellungs-Kit** –, lassen sich Ihre verschlüsselten Daten **nicht mehr entschlüsseln**: weder durch Kestic noch durch restic oder Ihren Speicheranbieter.
> - **Server- und Cloud-Anmeldedaten sind nicht im Wiederherstellungs-Kit enthalten.** *(Wenn Sie nur auf ein USB-Laufwerk oder in einen lokalen Ordner sichern, gibt es keine zusätzlichen Anmeldedaten.)* Bei Servern oder Cloud-Speichern enthält das Wiederherstellungs-Kit nur die Repository-Adresse und die **Wiederherstellungs-Passphrase** – bewahren Sie daher S3-Access-/Secret-Keys, REST-Zugangsdaten, SSH-Schlüssel oder sonstige Server-Logins sicher zusammen mit dem Wiederherstellungs-Kit auf.

<h2 id="metadata-snapshots">Metadaten-Snapshots</h2>

Zu jedem Backup legt Kestic einen winzigen Einstellungs-Snapshot (**Metadaten-Snapshot**) ab, der den Namen Ihres Backups, Quellordner, Ausschluss-Regeln, Zeitplan und Aufbewahrungseinstellungen enthält – jedoch keine Passwörter oder Anmeldedaten. Wenn Sie Ihr Repository auf einem neuen Computer wieder verbinden, liest Kestic diese Metadaten-Snapshots ein, sodass Sie Ihre Backups mit wenigen Klicks übernehmen können, statt alles neu anzulegen.

## Hintergrunddienst

Kestic trennt sein Hauptfenster von seinem **Hintergrunddienst** (im Hintergrund `kestic daemon`), der bei jeder Anmeldung an KDE Plasma automatisch startet. Wenn Sie das Kestic-Fenster schließen, laufen geplante Backups, Wiederholungsversuche und Wartung ruhig im Hintergrund weiter, und Sie öffnen Kestic jederzeit wieder über das kleine Symbol im **Systemabschnitt** (neben der Uhr).

*Neu bei Backups? Sie können die folgende Tabelle überspringen und direkt mit [Erstes Backup anlegen](../guides/first-backup.md) fortfahren.*

<h2 id="coming-from-restic">Sie kennen restic bereits?</h2>

Wenn Sie `restic` bereits kennen, zeigt diese Übersicht, wo sich die einzelnen restic-Konzepte und Befehle in Kestic befinden:

| restic-Konzept oder Befehl | Wo es in Kestic liegt |
| --- | --- |
| Repository (`-r` / `RESTIC_REPOSITORY`) | **Ziele** (Externes Laufwerk / USB, Ordner / anderer Datenträger, SFTP, REST-Server, S3-kompatibler Speicher sowie weitere Cloud-Speicher über **Repository-URL:** für B2/Azure/GS/Swift und **rclone-Remote:**) |
| `restic backup` + `--tag` | **Backups** – jedes Backup markiert seine Snapshots mit `kestic:<backup-id>` (plus einem Metadaten-Snapshot `kestic-meta:<backup-id>` ohne Passwörter oder Zugangsdaten) |
| `--exclude`, `--exclude-file`, `--iexclude-file`, `--exclude-caches`, `--exclude-if-present`, `--exclude-larger-than`, `--one-file-system` | Backup → **Ausschluss-Regeln** (eingebaute **Vorlagen** plus **Expertenmodus** für vollständige restic-Mustersyntax, `!`-Ausnahmen und **Pfad testen**) |
| `restic forget --keep-*` (`--group-by tags`) | Backup → **Aufbewahrung** (Vorlagen, eigene Anzahlen und `--keep-within*`-Zeiträume, interaktive Vorschau mit Angabe, welche Regel jeden Snapshot behält; eine wegen einer Sperre ausstehende Aufbewahrung lässt sich über das gelbe Warnbanner **Aufbewahrung jetzt anwenden…** beim Ziel, die dauerhafte Schaltfläche **Wartung jetzt ausführen…** oder über **Backups → `<Backup>` → Vollständige Konfiguration anzeigen → Wartung jetzt ausführen…** sofort anwenden) |
| `restic prune` und `restic check` | **Ziele → `<Ziel>` → Wartungszeitplan bearbeiten** (**Aufräumen** und **Prüfen** je Ziel geplant) sowie **Wartung jetzt ausführen…** (dauerhafte Schaltfläche mit Bestätigungsdialog, Testlauf-Vorschau und **Befehl anzeigen** zum sofortigen Ausführen von ausstehender Aufbewahrung, `prune` und `check`) |
| `restic unlock` | Fehlerhinweis (Backup/Lauf) oder Banner beim Ziel → **Sperre aufheben…** (fragt vor dem Entsperren nach Bestätigung), wenn eine alte Sperre blockiert |
| `restic ls`, `find`, `diff`, `restore`, `mount` | **Snapshots** (**Durchsuchen**, **Als Ordner einhängen…**, **Suche**, **Vergleichen…**, **Auswahl wiederherstellen…** / **Alles wiederherstellen…** / **Wiederherstellen…** mit Testlauf **Vorschau** vor jedem Überschreiben) |
| `restic forget <id>` + `prune` (manuelles Löschen) | **Snapshots** → Snapshot-Liste → **Löschen…** / **Snapshot löschen…** (mit Vorschau des freizugebenden Speicherplatzes vor **Endgültig löschen**; siehe [Snapshots löschen](../guides/delete-snapshots.md)) |
| `restic key add` / `key remove` (Schlüsselwechsel & Kit-Prüfung) | Ziel → **Sicherheit** → **Wiederherstellungs-Kit** (**Wiederherstellungs-Kit prüfen…**, **Kit erneuern…**) und **Repo-Passwort ändern…** *(wechselt sicher über gestuftes `key add` + `key remove`)* |
| Exakte Befehlszeile & Argumente | **Befehl anzeigen** (überall in `⋮`-Menüs und Aktionsdialogen verfügbar, auch ohne Expertenmodus) und **Verlauf → Befehle** |
| `RESTIC_REPOSITORY`, `RESTIC_PASSWORD_COMMAND`, Backend-Umgebungsvariablen | Ziel `⋮` → **Shell-Umgebung kopieren** (nutzt `kestic secret get`, legt nie Geheimnisse im Klartext ab) |
| Fremde / nicht zugeordnete Snapshots | **Snapshots → Weitere Snapshots** (durchsuchbar, einhängbar und wiederherstellbar; bleiben schreibgeschützt, sofern Sie keine Bereinigung aktivieren) |

Fehlt Ihnen eine bestimmte restic-Option? Kestic bietet dafür möglicherweise noch kein eigenes Feld – Sie können sie jederzeit über **Shell-Umgebung kopieren** im Terminal nutzen oder auf [GitHub](https://github.com/Swissbite/kestic/issues) einen Funktionswunsch melden.
