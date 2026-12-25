---
title: Fehlerbehebung
description: Leitfaden zu jeder Kestic-Fehlermeldung, häufigen Alltagsproblemen, lokaler Selbstdiagnose (Diagnose exportieren…) und datensparsamer Fehlermeldung.
section: troubleshooting
order: 30
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Jeder folgende Abschnitt entspricht einer Fehlermeldung, die Kestic in Benachrichtigungen, im Laufverlauf oder bei Verbindungstests von Zielen anzeigt. Ein Klick auf **Hilfe** in einem Fehlerbanner in Kestic springt direkt zum passenden Eintrag hier.

<h2 id="wrong_password">Gespeichertes Passwort stimmt nicht überein</h2>

**Code:** `wrong_password` (restic Exit 12)

**Meldung:** *Gespeichertes Passwort stimmt nicht überein*

**Ursache:** Das in Ihrem **Passwortspeicher** (KWallet / Secret Service) hinterlegte **Gespeicherte Passwort** entsperrt dieses Repository nicht – etwa weil das Passwort auf einem anderen Computer geändert oder zuvor falsch eingegeben wurde.

**Was zu tun ist:**

- Klicken Sie auf **Gespeichertes Passwort aktualisieren…** (direkt auf der Übersichtskarte, in den Backup-Details, in den Laufdetails oder bei den Ziel-Details / im Menü `⋮`).
- Geben Sie das aktuelle **Backup-Passwort** ein und klicken Sie auf **Prüfen und speichern**. Kestic prüft das Passwort am Repository, bevor es KWallet aktualisiert. *(Damit wird nur das in Kestic gespeicherte Passwort aktualisiert; um das eigentliche Passwort im Backup-Repository zu ändern, nutzen Sie nach dem Entsperren **Repo-Passwort ändern…** unter **Ziele → Sicherheit**.)*
- **Alltägliches Backup-Passwort verloren?** Geben Sie bei **Gespeichertes Passwort aktualisieren…** nicht Ihre Wiederherstellungs-Passphrase ein. Gehen Sie stattdessen so vor:
  1. Entfernen Sie die betroffenen Backups (**Aus Kestic entfernen…**) und das Ziel (**Ziel entfernen…**) aus Kestic – Ihre gespeicherten Snapshots werden dabei nicht berührt.
  2. Verbinden Sie das Ziel erneut mit aktiviertem **Dies ist eine Wiederherstellungs-Passphrase** (siehe [Auf neuen Computer umziehen & Wiederherstellungs-Kit](../guides/new-computer.md#adopt-backups-on-a-new-computer)).
  3. Kestic legt automatisch ein frisches alltägliches **Backup-Passwort** in KWallet an (während Ihr Wiederherstellungs-Kit offline bleibt) und lässt Sie Ihre Backups über **Backups übernehmen** zurückholen.

<h2 id="repo_missing">Repository fehlt</h2>

**Code:** `repo_missing` (restic Exit 10)

**Meldung:** *Repository fehlt*

**Ursache:** Am konfigurierten Ordner, Laufwerk, Cloud-Bucket oder an der Serveradresse wurde kein Backup-Repository gefunden.

**Was zu tun ist:**

- Prüfen Sie, ob Zielpfad, Einhängepunkt des externen Laufwerks oder Server-URL stimmen und ob das erwartete Laufwerk angeschlossen und geöffnet ist.
- Soll am Ziel bewusst ein neues Repository angelegt werden, öffnen Sie **Ziele → `⋮` → Verbindung bearbeiten…** (oder **Ziel hinzufügen…**) und legen ein neues Repository an.

<h2 id="locked">Repository ist gesperrt</h2>

**Code:** `locked` (restic Exit 11)

**Meldung:** *Repository ist gesperrt*

**Ursache:** Ein anderer `restic`-Prozess (auf diesem Rechner oder einem anderen Computer, der dasselbe Repository nutzt) hält eine Sperre, oder ein früherer Lauf ist abgestürzt und hat eine verwaiste Sperre hinterlassen.

**Was zu tun ist:**

- Läuft gerade ein anderes Backup oder eine Wartung, warten Sie den Abschluss ab – Kestic versucht es automatisch nach **5 Minuten**, **15 Minuten** und **60 Minuten** erneut.
- Sind Sie sicher, dass kein anderer `restic`-Prozess auf das Repository zugreift, klicken Sie im Fehlerbanner von Backup oder Lauf auf **Sperre aufheben…** (oder im Banner für verwaiste Sperren beim Ziel auf **Entsperren…**), um die alte Sperre zu entfernen (`restic unlock`).

<h2 id="destination_unreachable">Ziel nicht erreichbar, DNS-Fehler oder Zeitüberschreitung</h2>

**Code:** `destination_unreachable`

**Meldungen:**

- *Ziel nicht erreichbar*
- *Name des Ziels nicht gefunden (DNS)*
- *Der Server antwortet nicht. Prüfen Sie die Adresse und testen Sie erneut.*

**Ursache:** Kestic konnte Ihr externes Laufwerk, Ihre Netzwerkfreigabe oder Ihren Server nicht erreichen (etwa weil das Laufwerk ausgesteckt ist, keine Internetverbindung besteht oder der Servername per DNS nicht aufgelöst werden konnte).

**Was zu tun ist:**

- Prüfen Sie Ihre Internetverbindung, Ihr lokales Netzwerk oder VPN – bzw. stellen Sie sicher, dass Ihr externes USB-Laufwerk angeschlossen und geöffnet ist.
- Kontrollieren Sie Serveradresse, Port oder Ordnerpfad unter **Ziele → `⋮` → Verbindung bearbeiten…** und klicken Sie auf **Verbindung testen**.

<h2 id="source_unavailable">Quelle nicht verfügbar</h2>

**Code:** `source_unavailable`

**Meldung:** *Quelle nicht verfügbar*

**Ursache:** Ein oder mehrere Ordner in Ihren **Quellen** existieren derzeit nicht oder liegen auf einem Laufwerk, das noch nicht angeschlossen oder eingehängt ist.

**Was zu tun ist:**

- Schließen Sie das Laufwerk mit dem Quellordner an bzw. hängen Sie es ein und starten Sie den Lauf erneut.
- Wurde der Ordner absichtlich verschoben oder gelöscht, passen Sie den Quellpfad in den Backup-Einstellungen an.

<h2 id="auth_failed">Anmeldung am Ziel fehlgeschlagen</h2>

**Code:** `auth_failed`

**Meldungen:**

- *Anmeldung am Ziel fehlgeschlagen*
- *Der Server hat die Anmeldung mit Ihrem SSH-Schlüssel abgelehnt. Kopieren Sie Ihren öffentlichen Schlüssel mit `ssh-copy-id` auf den Server oder laden Sie den Schlüssel in den `ssh-agent`. Testen Sie danach erneut.*

**Ursache:** Der Speicher-Server oder Cloud-Anbieter hat Ihre Anmeldedaten abgelehnt (diese sind unabhängig von Ihrem **Backup-Passwort**).

**Was zu tun ist:**

- **REST- oder S3-Ziele:** Prüfen Sie Benutzername, Passwort bzw. **Access-Key** und **Secret-Key** unter **Ziele → `⋮` → Verbindung bearbeiten…**.
- **SFTP-Ziele:** Kopieren Sie Ihren öffentlichen SSH-Schlüssel auf den Server (`ssh-copy-id user@host`) oder laden Sie Ihren durch eine Passphrase geschützten Schlüssel in den `ssh-agent` (`ssh-add`), und klicken Sie dann auf **Verbindung testen**.
- **Weitere Cloud-Speicher und rclone-Ziele:** Prüfen Sie die am Ziel unter **Umgebungsvariablen** hinterlegten geheimen Einträge.

<h2 id="incomplete_snapshot">Gesichert – einige Dateien konnten nicht gelesen werden</h2>

**Code:** `incomplete_snapshot` (restic Exit 3)

**Meldung:** *Gesichert – bis auf einige Dateien, die Kestic nicht lesen durfte.*

**Ursache:** `restic` hat einen gültigen Snapshot aller übrigen Daten erstellt, konnte aber eine oder mehrere Dateien oder Ordner nicht lesen (etwa Dateien eines anderen Benutzerkontos, virtuelle/eingehängte Ordner wie FUSE-Mounts ohne Zugriff für Kestic oder temporäre Dateien, die während des Laufs verschwunden sind).

**Was zu tun ist:**

- Öffnen Sie den Lauf unter **Verlauf → Ergebnis → Nicht lesbare Dateien** (oder im Reiter **Protokoll**), um die genauen Pfade zu sehen, die nicht lesbar waren.
- Handelt es sich um vorübergehende oder unwichtige Dateien (etwa Programm-Caches), klicken Sie im Warnbanner auf **Ausschluss-Regeln öffnen…** – oder schließen Sie einzelne Einträge direkt unter **Verlauf → Ergebnis → Nicht lesbare Dateien** über **Zu Ausschluss-Regeln hinzufügen…** dauerhaft aus.
- Sind diese Dateien wichtig, korrigieren Sie die Leserechte für Ihr Benutzerkonto und starten Sie **Jetzt sichern**.

<h2 id="retention_pending">Aufbewahrung ausstehend</h2>

**Code:** `retention_pending`

**Meldung:** *Gesichert, Aufbewahrung noch nicht angewendet*

**Ursache:** Ihr Backup-Snapshot ist gelungen, das Anwenden der Aufbewahrungsregeln (`restic forget`) konnte jedoch noch nicht abgeschlossen werden (etwa weil das Repository vorübergehend gesperrt war).

**Was zu tun ist:**

- Sie müssen nicht sofort eingreifen: Kestic holt die ausstehende Aufbewahrung beim nächsten Backup- oder Wartungslauf automatisch nach.
- Sie können die ausstehende Aufbewahrung auch sofort über das gelbe Warnbanner **Aufbewahrung jetzt anwenden…** auf der Detailseite des Ziels, über die dauerhafte Schaltfläche **Wartung jetzt ausführen…** im Abschnitt **Wartung** oder über **Backups → `<Backup>` → Vollständige Konfiguration anzeigen → Wartung jetzt ausführen…** anwenden (jeweils mit Bestätigungsdialog, Testlauf-Vorschau und **Befehl anzeigen**).

<h2 id="append_only">Ziel erlaubt nur Anhängen</h2>

**Code:** `append_only`

**Meldung:** *Das Ziel erlaubt nur Anhängen. Die Aufbewahrung kann hier keine alten Snapshots entfernen.*

**Ursache:** Der Zielserver erlaubt nur das Hinzufügen neuer Daten und blockiert jedes Löschen (Append-only- oder unveränderlicher Modus; `restic forget`, `restic prune` oder `restic key remove` erhalten dabei meist einen `HTTP 403`-Berechtigungsfehler).

**Was zu tun ist:**

- Ziele, die nur Anhängen erlauben, werden in der aktuellen Version von Kestic nicht unterstützt; siehe [Bekannte Einschränkungen](../reference/known-limitations.md#append-only-destinations).
- Wenn Kestic Aufbewahrung und Wartung auf diesem Ziel verwalten soll, schalten Sie den Append-only-Modus auf dem Server ab (oder wechseln Sie zu einem regulär beschreibbaren Ziel).

<h2 id="cancelled">Lauf abgebrochen</h2>

**Code:** `cancelled`

**Meldung:** *Vom Benutzer abgebrochen*

**Ursache:** Sie haben den Lauf manuell abgebrochen, oder Kestic hat ihn sauber unterbrochen, weil der Computer in den Ruhezustand ging oder heruntergefahren wurde.

**Was zu tun ist:**

- Starten Sie den Lauf manuell über **Jetzt sichern** neu, oder lassen Sie Kestic ihn bei nächster Gelegenheit automatisch nachholen.

<h2 id="secret_store_locked">Passwortspeicher ist gesperrt</h2>

**Code:** `secret_store_locked`

**Meldung:** *Der Passwortspeicher (KWallet) ist gesperrt. Kestic kann nicht auf die Ziele zugreifen.*

**Ursache:** Ihr Desktop-**Passwortspeicher** (KWallet / Secret Service von KDE) ist gesperrt, sodass Kestic weder Ihr **Backup-Passwort** noch Server-Zugangsdaten lesen kann.

**Was zu tun ist:**

- Klicken Sie in der Benachrichtigung oder im Fensterbanner auf **Entsperren…**, um die Entsperr-Abfrage von Secret Service / KWallet auszulösen. Sobald er entsperrt ist, arbeitet Kestic automatisch weiter.

<h2 id="restic_unavailable">restic fehlt oder ist zu alt</h2>

**Code:** `restic_unavailable`

**Meldungen:**

- *restic ist nicht verfügbar oder zu alt.*
- *restic ist zu alt; Kestic benötigt mindestens 0.18.0.*
- *restic nicht gefunden; mindestens 0.18.0 erforderlich.*

**Ursache:** Kestic konnte an der eingestellten **restic-Quelle** kein `restic`-Programm finden, das die Mindestversion (`0.18.0`) erfüllt.

**Was zu tun ist:**

- Öffnen Sie **☰ → Kestic einrichten…**, klicken Sie auf **restic-Quelle ändern…**, wählen Sie **Von Kestic verwaltet** und bestätigen Sie mit **Übernehmen**, damit Kestic automatisch eine geprüfte offizielle restic-Ausgabe herunterlädt.
- Alternativ installieren Sie `restic` `0.18.0` oder neuer über Ihr Linux-System oder hinterlegen einen gültigen eigenen Pfad zu `restic` unter **Kestic einrichten…**.

<h2 id="host_key_unknown">Unbekannter SSH-Server</h2>

**Code:** `host_key_unknown`

**Meldung:** *Unbekannter Server*

**Ursache:** Kestic kennt die Sicherheitskennung (SSH-Host-Schlüssel) dieses SFTP-Servers noch nicht – sie ist noch nicht in Ihrer Liste vertrauenswürdiger Server (`~/.ssh/known_hosts` oder Kestics eigener `known_hosts`-Datei) gespeichert.

**Was zu tun ist:**

- Klicken Sie in Kestic auf **Server vertrauen…**, vergleichen Sie den angezeigten SHA-256-**Fingerprint** mit Ihrem Server (etwa durch `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` auf dem Server) und bestätigen Sie **Server vertrauen**.

<h2 id="host_key_changed">SSH-Host-Schlüssel des Servers hat sich geändert</h2>

**Code:** `host_key_changed`

**Meldung:** *Der Server meldet sich anders als bisher*

**Ursache:** Der SFTP-Server hat einen anderen SSH-Host-Schlüssel vorgelegt als bei der bisherigen Verbindung gespeichert war. Das kann regulär nach einer Neuinstallation des Servers oder einem Schlüsselwechsel auftreten, kann aber auch bedeuten, dass jemand Ihre Verbindung abfängt (Man-in-the-Middle-Angriff) oder die Serveradresse auf einen anderen Rechner zeigt.

**Was zu tun ist:**

- **Zuerst prüfen:** Klären Sie mit der Server-Administration (oder direkt auf Ihrem eigenen Server), ob sich der Host-Schlüssel berechtigt geändert hat, und vergleichen Sie den neuen SHA-256-Fingerprint.
- **Liegt der alte Schlüssel in Kestics eigener `known_hosts`-Datei:** Öffnen Sie **Ziele → `⋮` → Verbindung bearbeiten…**, klicken Sie auf **Verbindung testen**, dann auf **Schlüssel neu bestätigen…**, prüfen Sie den neuen Fingerprint und bestätigen Sie mit **Neuen Schlüssel übernehmen**.
- **Liegt der alte Schlüssel in `~/.ssh/known_hosts`:** Entfernen Sie den veralteten Eintrag nach Prüfung des Fingerprints im Terminal:

  ```bash
  ssh-keygen -R <host>
  # Oder bei einem abweichenden SSH-Port:
  ssh-keygen -R "[<host>]:<port>"
  ```

  Kehren Sie danach zu Kestic zurück und klicken Sie auf **Verbindung testen**, um dem neuen Schlüssel zu vertrauen.

<h2 id="certificate_untrusted">Serverzertifikat nicht vertrauenswürdig</h2>

**Code:** `certificate_untrusted`

**Meldung:** *Dem Zertifikat des Servers wird nicht vertraut. Installieren Sie die Zertifizierungsstelle des Servers im System.*

**Ursache:** Ihr HTTPS-`rest-server` verwendet ein selbst signiertes Zertifikat oder eine private Zertifizierungsstelle (CA), der das Betriebssystem noch nicht vertraut.

**Was zu tun ist:**

- Folgen Sie [Eigener Server mit eigenem Zertifikat](../guides/custom-certificate.md), um Ihr CA-Zertifikat mit `sudo update-ca-certificates` unter `/usr/local/share/ca-certificates/` zu installieren, und klicken Sie danach auf **Verbindung testen**.

<h2 id="path_not_in_snapshot">Pfad nicht im Snapshot</h2>

**Code:** `path_not_in_snapshot`

**Meldung:** *Der gewählte Ordner fehlt im Snapshot*

**Ursache:** Die ausgewählte Datei oder der Ordner ist im gewählten Snapshot nicht enthalten (etwa weil sie später erstellt oder früher gelöscht wurde).

**Was zu tun ist:**

- Wählen Sie ein anderes Snapshot-Datum oder nutzen Sie **Snapshots → Suche**, um zu finden, in welchen Snapshots die Datei vorkommt.

<h2 id="snapshot_missing">Snapshot existiert nicht mehr</h2>

**Code:** `snapshot_missing`

**Meldung:** *Der Snapshot existiert am Ziel nicht mehr*

**Ursache:** Der Snapshot wurde seit dem Laden der Liste aus dem Repository entfernt (etwa durch Aufbewahrung `forget`, manuelles Löschen oder durch einen anderen Computer).

**Was zu tun ist:**

- Aktualisieren Sie die Snapshot-Liste unter **Snapshots** und wählen Sie einen verfügbaren Snapshot.

<h2 id="invalid_target">Ungültiger Wiederherstellungsordner</h2>

**Code:** `invalid_target`

**Meldungen:**

- *Dieser Ordner lässt sich zum Wiederherstellen nicht verwenden*
- *Wiederherstellen nach `<path>` ist nicht sicher möglich. Stattdessen „In neuen Ordner“ wählen.*

**Ursache:** Der gewählte Wiederherstellungsordner ist unsicher oder unbrauchbar – häufige Gründe sind:

- eine Netzwerkadresse (etwa `smb://` oder `sftp://`) statt eines lokalen Ordners oder angeschlossenen Laufwerks,
- ein Pfad innerhalb eines angelegten Kestic-Repositories,
- Kestics eigener Konfigurations- oder Verlaufsordner,
- ein Ordner, der nicht existiert oder in dem Sie keine Schreibrechte haben, oder
- eine abgelaufene oder fehlende **Vorschau** beim Wiederherstellen in einen vorhandenen, nicht leeren Ordner.

**Was zu tun ist:**

- Wählen Sie die Standardoption **In neuen Ordner** (sicherste Wahl), oder wählen Sie einen beschreibbaren lokalen Ordner und lassen Sie die **Vorschau** vor dem Bestätigen durchlaufen.

<h2 id="unknown">Unbekannter Fehler</h2>

**Code:** `unknown`

**Meldungen:**

- *Unbekannter Fehler (Code N)*
- *Backup-Befehl fehlgeschlagen*
- *Mit Warnung gesichert*

**Ursache:** `restic` wurde mit einem unerwarteten Fehler beendet, der auf keines der oben genannten konkreten Probleme passt.

**Was zu tun ist:**

- Öffnen Sie **Verlauf → Protokoll**, um die vollständige restic-Fehlermeldung zu lesen, und prüfen Sie **Verlauf → Befehle**, um den genauen ausgeführten Befehl zu sehen.
- Prüfen Sie [Häufige Probleme im Alltag](#common-real-world-issues) weiter unten (Platte voll, Cache voll, Berechtigungen).
- Für eine genauere Analyse öffnen Sie **Ziele → `⋮` → Shell-Umgebung kopieren** und untersuchen Sie das Repository mit `restic` im Terminal.

<h2 id="common-real-world-issues">Häufige Probleme im Alltag</h2>

### Festplatte oder Cache voll (`no space left on device`)

- **Ziellaufwerk voll:** Prüfen Sie den freien Speicherplatz Ihres Backup-Laufwerks in Dolphin (oder mit `df -h`). Öffnen Sie **Ziele → `<Ziel>`** und klicken Sie im Abschnitt **Wartung** auf **Wartung jetzt ausführen…** (oder bei ausstehender Aufbewahrung auf **Aufbewahrung jetzt anwenden…** im gelben Warnbanner bzw. **Wartung jetzt ausführen…** unter **Backups → `<Backup>` → Vollständige Konfiguration anzeigen**), um ausstehende Aufbewahrung, **Aufräumen** (`restic prune`) und **Prüfen** (`restic check`) direkt in Kestic mit Vorschau auszuführen. Sie können außerdem den Zeitplan unter **Ziele → `<Ziel>` → Wartungszeitplan bearbeiten** anpassen, Ihre Aufbewahrungsregeln straffen oder nicht benötigte große Ordner über [Ausschluss-Regeln](../guides/exclude-rules.md) ausschließen.
- **Lokaler Cache voll (`~/.cache/restic`):** `restic` legt in `.cache/restic` in Ihrem persönlichen Ordner temporäre Indexdateien ab, um Backups zu beschleunigen. Ist Ihre Systemplatte fast voll, leeren Sie den Papierkorb und schaffen Sie freien Platz – oder bereinigen Sie veraltete restic-Cache-Ordner (`restic cache --cleanup` über **Shell-Umgebung kopieren**).

### Prüffehler (`check`)

Wenn ein geplantes oder manuelles **Prüfen (`check`)** Fehler meldet:

- Verfallen Sie **nicht** in Panik und löschen Sie weder Ihr Repository noch führen Sie blind destruktive Reparaturbefehle aus.
- Prüfen Sie unter **Verlauf → Protokoll**, ob der Fehler nur auf eine vorübergehende Lese- oder Netzwerkstörung oder auf eine beschädigte Sicherungsdatei im Repository hinweist.
- Warten Sie bei stabilem Netzwerk oder Laufwerk den nächsten geplanten **Prüfen**-Lauf ab (Zeitplan unter **Ziele → `<Ziel>` → Wartungszeitplan bearbeiten**) – oder führen Sie ein reines, nur lesendes `restic check` über **Shell-Umgebung kopieren** aus *(beachten Sie, dass **Wartung jetzt ausführen…** vor dem **Prüfen** (`check`) auch **Aufräumen** (`prune`) ausführt; bei Verdacht auf Beschädigung sollte zuerst nur lesendes `restic check` laufen)*. Bleibt eine Beschädigung bestehen, folgen Sie der [offiziellen restic-Anleitung zu Troubleshooting & Reparatur](https://restic.readthedocs.io/en/stable/077_troubleshooting.html) über **Shell-Umgebung kopieren**.

### Hintergrunddienst (`kestic daemon`) läuft nicht

Geplante Backups setzen voraus, dass der Hintergrunddienst von Kestic (`kestic daemon`) in Ihrer Plasma-Sitzung läuft.

- Prüfen Sie, ob das Kestic-Symbol im **Systemabschnitt** sichtbar ist und Kestic nicht über **Kestic beenden…** gestoppt wurde.
- Das Öffnen der Kestic-Anwendung startet oder verbindet sich erneut mit dem Hintergrunddienst; Sie können ihn auch manuell mit `kestic daemon` starten oder seine Protokolle einsehen mit:

  ```bash
  journalctl --user -t kestic -n 100
  ```

### Externes USB-Laufwerk nur lesbar eingehängt

Wenn Backups auf ein USB-Laufwerk mit `read-only file system` oder Berechtigungsfehlern scheitern:

- Prüfen Sie, ob das Laufwerk oder ein SD-Karten-Adapter einen mechanischen Schreibschutzschalter hat.
- Laufwerke für Windows (`NTFS` oder `exFAT`), die ohne sicheres Auswerfen abgezogen – oder mit Windows-Schnellstart genutzt – wurden, hängt Linux oft **nur lesbar** ein, um Datenverlust zu verhindern. Werfen Sie das Laufwerk sicher aus und prüfen Sie es auf Dateisystemfehler (etwa unter Windows oder in der KDE-Partitionsverwaltung). Wird das Laufwerk ausschließlich für Linux-Backups genutzt, empfiehlt sich das Formatieren auf das Linux-eigene Dateisystem `ext4` (nachdem Sie etwaige wichtige Dateien gesichert haben).

<h3 id="different-drive-connected-usb-uuid-mismatch">Anderes Laufwerk angeschlossen (abweichende USB-Kennung)</h3>

Wenn Kestic **`<Ziel>`: Anderes Laufwerk angeschlossen** meldet (*Das angeschlossene Laufwerk passt nicht zum gespeicherten Ziel. Backups sind pausiert, bis das ursprüngliche Laufwerk angeschlossen wird.*):

- Kestic prüft vor jedem Lauf die Dateisystem-Kennung (UUID) Ihres **Externes Laufwerk / USB**-Ziels, damit niemals versehentlich auf ein anderes am selben Ordner eingehängtes Laufwerk gesichert wird.
- Hängen Sie das andere Laufwerk aus und schließen Sie das ursprüngliche Backup-Laufwerk an – sobald die erwartete UUID eingehängt ist, laufen Backups automatisch weiter.
- Haben Sie das Laufwerk absichtlich neu formatiert (ein leerer Ordner am selben Einhängepunkt), öffnen Sie **Ziele → `⋮` → Verbindung bearbeiten…**, um ein neues Repository anzulegen; wechseln Sie auf ein anderes Laufwerk oder ein anderes bestehendes Repository, legen Sie es stattdessen über **Ziele → Ziel hinzufügen…** neu an.

<h2 id="diagnosing-unexpected-behavior">Unerwartetes Verhalten selbst eingrenzen</h2>

Verhält sich ein Backup oder eine Wiederherstellung unerwartet, können Sie den lokalen Zustand von Kestic prüfen, indem Sie für sich selbst einen Diagnosebericht exportieren – Kestic sendet **keine** Telemetrie, Nutzungsdaten oder automatischen Absturzberichte:

1. Öffnen Sie das Hauptmenü (**☰**) rechts oben und wählen Sie **Diagnose exportieren…**.
2. Warten Sie, bis Kestic den Bericht zusammengestellt hat, und klicken Sie auf **Als Datei speichern…** (Standarddateiname `kestic-diagnostics-<YYYY-MM-DD>.txt`, nur für Ihr Benutzerkonto lesbar, Dateirechte `0600`).

**Was enthalten ist:** Ihre Kestic- und restic-Versionen, die letzten 50 Backup-, Wartungs- und Wiederherstellungsläufe samt Befehlen (ohne Geheimwerte), aktuelle Protokolle des Hintergrunddienstes (bis zu 7 Tage / 2.000 Zeilen von `kestic daemon`) sowie Ihre Einstellungsdatei `config.toml`. `config.toml` enthält nur nicht-geheime Einstellungen – **lokale Ordnerpfade, Benutzernamen und Server-Hostnamen bleiben jedoch im Bericht sichtbar**, damit Sie nachvollziehen können, was passiert ist.

**Was automatisch entfernt wird (ersetzt durch `***REDACTED***`):** Alle gespeicherten Passwörter aus KWallet / Secret Service, Wiederherstellungs-Passphrasen, Server-/Cloud-Access-Keys, Anmelde-Tokens sowie Passwörter innerhalb von Server-URLs.

<h2 id="reporting-a-bug">Einen Fehler melden</h2>

> **GitHub Issues sind öffentlich.** Jede Person im Internet kann Meldungen und Anhänge unter [https://github.com/Swissbite/kestic/issues](https://github.com/Swissbite/kestic/issues) lesen. Hängen Sie **keinen** vollständigen Diagnosebericht ungeprüft an.

1. Beschreiben Sie, was geschehen ist, Ihre Kestic-Version (**☰ → Über Kestic**), die genaue Fehlermeldung oder den Fehlercode sowie die Schritte zum Nachstellen.
2. Wenn Sie Auszüge aus einem Diagnosebericht oder Laufprotokoll teilen möchten, geben Sie **nur geprüfte oder bereinigte Ausschnitte** weiter, die für das Problem nötig sind – und ersetzen Sie lokale Pfade, Benutzernamen oder Server-Hostnamen, die Sie nicht veröffentlichen möchten.
