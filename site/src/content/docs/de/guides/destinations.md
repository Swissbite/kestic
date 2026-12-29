---
title: Ziele
description: Unterstützte Backup-Ziele in Kestic mit konkreten Beispielen – USB-Laufwerke, lokale Ordner, SFTP, REST, S3 sowie weitere Cloud-Speicher und rclone.
section: guides
order: 23
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Ein **Ziel** beherbergt ein restic-Repository. Kestic unterstützt sechs Zielkategorien, prüft Adressen und Zugangsdaten vor dem Speichern und kontrolliert die Verfügbarkeit vor dem Start geplanter Läufe.

> **Welches Ziel soll ich wählen?**
>
> - **Einfachster Start:** **Externes Laufwerk / USB** – schließen Sie ein eigenes USB-Laufwerk an und verwahren Sie es außerhalb der Sicherungszeiten getrennt vom Laptop.
> - **Zweite interne Platte:** **Ordner / anderer Datenträger** – bequem, aber denken Sie daran, dass ein *einziges* Backup auf derselben internen Platte wie Ihre Daten Sie bei Plattenausfall oder Diebstahl nicht schützt.
> - **Außer Haus / entfernt:** **NAS / Server per SSH (SFTP)**, **REST-Server**, **S3-kompatibler Speicher**, **Cloud-Speicher** (Backblaze B2, Azure, Google Cloud, Swift) oder **Cloud-Dienste über rclone**.

## Unterstützte Ziel-Arten

### Externes Laufwerk / USB

Für die meisten Desktop- und Laptop-Nutzer die beste Wahl für den Start.

1. Stecken Sie Ihr USB-Laufwerk ein (falls KDE Plasma fragt, ob es eingehängt oder geöffnet werden soll, hängen Sie es zuerst ein).
2. Wählen Sie in Kestic **Externes Laufwerk / USB** und wählen Sie Ihr Laufwerk aus der Liste.
3. Wählen Sie einen Ordner auf dem Laufwerk (oder übernehmen Sie den vorgeschlagenen Pfad), legen Sie Ihr **Backup-Passwort** fest und klicken Sie auf **Verbindung testen**.

Kestic erkennt das Laufwerk selbst (an seiner eindeutigen Dateisystem-Kennung / UUID), findet es also auch dann wieder, wenn sich der Einhängepunkt ändert.

- **Automatische Sicherung beim Anschließen:** Unter **Backup → Zeitplan** können Sie **Beim Anschließen des Laufwerks** mit einem wählbaren **Mindestabstand** (`1`–`720` Stunden, Standard `24` Stunden) einstellen, sodass ein Backup automatisch startet, sobald Sie das Laufwerk einstecken und einhängen. Auch andere Zeitpläne warten ruhig, bis das Laufwerk angeschlossen ist.
- **Ruhiger Zustand & Erinnerung bei getrenntem Laufwerk:** Ist Ihr USB-Laufwerk abgesteckt, zeigt Kestic ruhig **Laufwerk nicht eingesteckt** an und markiert das Backup niemals als **überfällig**. Für jedes geplante Backup (außer **Nur manuell**) ist standardmäßig nach **14 Tagen** ohne Verbindung eine sanfte Erinnerung aktiv (**Laufwerk seit N Tagen nicht eingesteckt** sowie eine Erinnerungs-Benachrichtigung höchstens einmal alle **7 Tage**). Unter **Backup → Zeitplan → Überwachung → Nicht angeschlossenes Laufwerk:** lässt sich diese Frist (`1`–`365` Tage) anpassen.
- **Auswurfschutz & Sicher entfernen:** Solange auf einem USB-Laufwerk ein Backup, eine Wiederherstellung oder eine Wartung läuft, hält Kestic das Laufwerk aktiv beschäftigt, damit es nicht versehentlich während eines Laufs ausgeworfen wird. Nach einem sauber abgeschlossenen Backup – sobald keine weiteren eingereihten oder fälligen Arbeiten auf dem Laufwerk mehr anstehen – sendet Kestic eine Desktop-Benachrichtigung (**Backup auf „`<Laufwerk oder Ziel>`“ abgeschlossen** – *Sie können das Laufwerk jetzt sicher entfernen.*, mit dem Namen des Laufwerks oder Ziels) samt Aktion **Sicher entfernen**. Sie können **Sicher entfernen** außerdem direkt auf der Übersichtskarte (nach erfolgreichem Backup), in den Backup-Details oder auf der Ziel-Detailseite anklicken. Kestic hängt die Partition sauber aus (ohne erzwungenes Aushängen, falls noch ein anderes Programm darauf zugreift), sperrt gegebenenfalls eine LUKS-Verschlüsselung und schaltet das physische Laufwerk ab bzw. wirft es aus, sofern keine weiteren Partitionen darauf mehr eingehängt sind.
- **Schutz vor Verwechslung (UUID-Prüfung):** Da Kestic das Laufwerk an seiner eindeutigen Dateisystem-Kennung (UUID) erkennt, löst ein *anderes* Laufwerk am selben Einhängepunkt den Hinweis **Anderes Laufwerk angeschlossen** aus und pausiert Backups auf dieses Ziel, bis das ursprüngliche Laufwerk angeschlossen wird (siehe [Fehlerbehebung](../troubleshooting/index.md#different-drive-connected-usb-uuid-mismatch)).
- **Handelsübliche USB-Laufwerke:** Laufwerke mit `exFAT` oder `NTFS` funktionieren unter KDE Plasma meist direkt, sofern sie für Ihren Benutzer beschreibbar eingehängt sind.
- **Eigene Linux-Backup-Laufwerke:** `ext4`, `btrfs` oder `xfs` sind für dauerhafte Backups die zuverlässigsten Dateisysteme. Vermeiden Sie `FAT32` (es kann keine Dateien größer als 4 GB speichern). Ist ein neues Laufwerk ab Werk als `FAT32` formatiert und ausschließlich für Linux-Backups gedacht, können Sie es in der KDE-Partitionsverwaltung auf `ext4` umformatieren *(Warnung: beim Formatieren werden alle vorhandenen Daten auf dem Laufwerk gelöscht)*.

### Ordner / anderer Datenträger (lokaler Ordner)

Speichert das Repository unter einem beliebigen Pfad auf einem lokal eingehängten Datenträger – etwa einer zweiten internen SSD oder einer dauerhaft eingehängten Datenpartition.

- **Beispiel-Pfad:** `/mnt/backup-disk/kestic-repo`
- **Automatischer Selbstschutz:** Liegt ein lokaler Zielordner innerhalb einer Ihrer Backup-Quellen, schließt Kestic diesen Repository-Ordner automatisch aus, damit sich ein Backup niemals selbst sichert.

### NAS / Server per SSH (SFTP)

Verbindet sich über SSH mit einem NAS, Heimserver oder Speicherpaket unter Verwendung des `sftp:`-Backends von restic.

- **Beispielfelder:**
  - **Host:** `nas.local` (oder `backup.example.com` oder eine IP-Adresse)
  - **Port:** `22` (Standard)
  - **Benutzer:** `backup`
  - **Pfad:** `/srv/backups/laptop`
  - *(Resultierende restic-URL: `sftp://backup@nas.local:22//srv/backups/laptop`)*
- **SSH-Anmeldung:** Kestic nutzt Ihren SSH-Schlüssel oder einen laufenden `ssh-agent` (keine interaktiven SSH-Passwörter). Kopieren Sie Ihren öffentlichen Schlüssel zuerst auf den Server:

  ```bash
  ssh-copy-id backup@nas.local
  ```

  Ist Ihr privater Schlüssel mit einer Passphrase geschützt, laden Sie ihn in den `ssh-agent` (`ssh-add`) oder Ihre KDE-Plasma-SSH-Verwaltung, damit unbeaufsichtigte Läufe sich verbinden können.
- **Vertrauen in den Host-Schlüssel:** Bei der ersten Verbindung zu einem neuen Server zeigt Kestic den SHA-256-**Fingerprint** des Servers und bittet Sie, ihn über **Server vertrauen…** zu prüfen; vertrauenswürdige Schlüssel speichert Kestic in seiner eigenen `known_hosts`-Datei. Ändert sich später der Schlüssel eines Servers, blockiert Kestic die Verbindung, bis Sie den Vorfall geprüft und ausdrücklich bestätigt haben.

### REST-Server

Verbindet sich mit einem [restic `rest-server`](https://github.com/restic/rest-server) über HTTPS (empfohlen) oder HTTP (nur in einem vertrauenswürdigen privaten Netz).

- **Beispiel-URL:** `https://backup.example.com:8000/alice/`
  *(Geben Sie eine reine `https://…`- oder `http://…`-URL ohne `rest:` und ohne eingebettetes `user:pass@` ein – Kestic stellt `rest:` automatisch voran und übergibt Zugangsdaten sicher über `RESTIC_REST_USERNAME` und `RESTIC_REST_PASSWORD`.)*
- **Anmeldung:** Optionaler Benutzername und Passwort (gesichert in KWallet / Secret Service).
- **Selbst signierte oder private CA-Zertifikate:** Verwendet Ihr `rest-server` eine interne Zertifizierungsstelle, folgen Sie [Eigener Server mit eigenem Zertifikat](./custom-certificate.md).

### S3-kompatibler Speicher

Verbindet sich mit Amazon S3 oder jedem S3-kompatiblen Anbieter (etwa MinIO, Hetzner Object Storage, Wasabi, Cloudflare R2 oder Scaleway).

- **Beispielfelder:**
  - **Endpoint:** `https://s3.eu-central-1.amazonaws.com` (oder `https://minio.local:9000`)
  - **Bucket:** `my-kestic-backups` (3–63 Kleinbuchstaben, Ziffern, Punkte oder Bindestriche)
  - **Pfad:** *(optional)* `laptop` (Unterordner-Präfix im Bucket)
  - **Region:** *(optional)* `eu-central-1` (als `AWS_DEFAULT_REGION` übergeben)
  - **Access-Key** & **Secret-Key:** Sicher in KWallet / Secret Service gespeichert.
  - *(Resultierende restic-URL: `s3:https://s3.eu-central-1.amazonaws.com/my-kestic-backups/laptop`)*

### Weitere Cloud-Speicher und rclone (Backblaze B2, Azure, Google Cloud, Swift und rclone)

Unter **Cloud-Speicher** (**Backblaze B2**, **Azure**, **Google Cloud**, **Swift**) und **Cloud-Dienste über rclone** (**rclone**) tragen Sie die Zieladresse im Feld **Repository-URL:** bzw. **rclone-Remote:** ein und legen bei Bedarf eigene **Umgebungsvariablen** pro Ziel an:

| Backend | Beispieleingabe in Kestic | Typische Umgebungsvariablen |
| --- | --- | --- |
| **Backblaze B2** | `b2:my-bucket:laptop` | `B2_ACCOUNT_ID`, `B2_ACCOUNT_KEY` (geheim) |
| **Azure Blob Storage** | `azure:backups:/laptop` | `AZURE_ACCOUNT_NAME`, `AZURE_ACCOUNT_KEY` (geheim) oder `AZURE_ACCOUNT_SAS` (geheim) |
| **Google Cloud Storage** | `gs:my-bucket:/laptop` | `GOOGLE_PROJECT_ID`, `GOOGLE_APPLICATION_CREDENTIALS` |
| **OpenStack Swift** | `swift:backups:/laptop` | `OS_AUTH_URL`, `OS_USERNAME`, `OS_PASSWORD` (geheim), … |
| **rclone** | `gdrive:Backups/laptop` *(Kestic ergänzt `rclone:` automatisch)* | Erfordert ein auf dem System installiertes `rclone` und ein im Terminal mit `rclone config` angelegtes Remote |

Markieren Sie Zugangsdaten-Variablen mit **Geheim**, damit Kestic deren Werte ausschließlich in KWallet / Secret Service hält und niemals in `config.toml` schreibt. Vor jedem restic-Aufruf leert Kestic bereits in Ihrer Shell gesetzte Cloud-Umgebungsvariablen, sodass ein Backup-Lauf nie versehentlich auf ein fremdes Konto schreibt.

Alle backend-spezifischen Variablen und URL-Formate finden Sie in der [offiziellen restic-Anleitung zum Anlegen eines Repositories](https://restic.readthedocs.io/en/stable/030_preparing_a_new_repo.html).

## Bestehendes, nicht von Kestic angelegtes Repository verbinden

Sie haben bereits ein restic-Repository, das über die Befehlszeile oder ein anderes Programm erstellt wurde? Sie können es sicher in Kestic einbinden:

1. Klicken Sie auf der Startseite auf **Bestehendes Backup verbinden…** – oder öffnen Sie **Ziele → Ziel hinzufügen…**, wählen Sie die passende Ziel-Art, tragen Sie die Zieldaten ein und klicken Sie auf **Verbindung testen** (Kestic erkennt das bestehende Repository automatisch und fragt nach dessen Passwort; im **Expertenmodus** können Sie auch ausdrücklich **Bestehendes Repository verbinden** wählen).
2. Geben Sie das **Backup-Passwort** ein und klicken Sie auf **Verbindung testen**, um den Zugriff zu prüfen.
3. Vorhandene Snapshots ohne Kestic-Tag erscheinen unter **Snapshots → Weitere Snapshots**, wo Sie sie durchsuchen, einhängen, vergleichen und wiederherstellen können. Kestic belässt sie schreibgeschützt, sofern Sie keine Bereinigung nicht zugeordneter Snapshots aktivieren, und neue Kestic-Backups auf demselben Ziel nutzen ihre eigenen `kestic:<backup-id>`-Tags (siehe [Grundbegriffe](../explanation/concepts.md#coming-from-restic)).

## Ziel bearbeiten oder entfernen

- **Verbindung bearbeiten…** (`⋮`-Menü eines Ziels): Aktualisieren Sie Host, Pfad, Zugangsdaten oder Namen, falls ein Server umgezogen ist oder sich Zugangsdaten geändert haben. Wenn ein bestehendes Repository verbunden wird, können Sie hier – ebenso wie unter **Ziele → Sicherheit** – direkt **Gespeichertes Passwort aktualisieren…** öffnen, um das auf diesem Rechner gespeicherte Passwort zu ändern, ohne das Passwort des Repositories selbst anzupassen. Kestic prüft die Repository-ID und verhindert, dass ein bestehendes Ziel unbemerkt auf ein *anderes* Repository umgebogen wird – nutzen Sie **Als neues Ziel hinzufügen…**, wenn Sie ein getrenntes Repository verbinden möchten.
- **Ziel entfernen…** (`⋮`-Menü): Entfernt das Ziel aus der Kestic-Konfiguration, **ohne Dateien oder Snapshots auf dem Ziel zu löschen**. Verknüpfte Backups müssen Sie zuvor aus Kestic entfernen.

## Ziele, die nur Anhängen erlauben

Ziele im Append-only-Modus (unveränderlich) werden in der aktuellen Version von Kestic **nicht unterstützt**, da Aufbewahrung und Wartung `restic forget` und `restic prune` ausführen. Einzelheiten finden Sie unter [Bekannte Einschränkungen](../reference/known-limitations.md#append-only-destinations).
