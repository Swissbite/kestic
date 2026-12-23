---
title: Auf neuen Computer umziehen & Wiederherstellungs-Kit
description: Wiederherstellungs-Kit erzeugen und aufbewahren, Backup-Passwort ändern, bestehende Backups auf einem neuen Computer übernehmen oder ein Repository direkt mit restic öffnen.
section: guides
order: 22
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Ihre verschlüsselten Backups nützen Ihnen nur dann, wenn Sie sie auch dann noch öffnen können, falls Ihr Computer defekt ist, gestohlen wurde oder ersetzt wird. Genau dafür ist das **Wiederherstellungs-Kit** gedacht: ein unabhängiger Ersatzschlüssel, den Sie außerhalb dieses Computers aufbewahren.

> **Wichtige Hinweise vorab:**
>
> - **Der Verlust beider Schlüssel bedeutet endgültigen Datenverlust:** Wenn Sie **sowohl** Ihr **Backup-Passwort** als auch Ihr **Wiederherstellungs-Kit** verlieren, kann niemand Ihr Repository mehr entschlüsseln.
> - **Server- und Cloud-Zugangsdaten sind nicht im Wiederherstellungs-Kit gespeichert:** Das Wiederherstellungs-Kit enthält die Adresse des Repositories, Ihre **Wiederherstellungs-Passphrase** und eine kurze Anleitung – es enthält bewusst **keine** Server- oder Cloud-Zugangsdaten (etwa S3-Access-/Secret-Keys, REST-Benutzername/-Passwort, SSH-Privatschlüssel oder sonstige Server-Logins). *(Wenn Sie nur ein USB-Laufwerk oder einen lokalen Ordner verwenden, gibt es keine zusätzlichen Zugangsdaten.)* Bewahren Sie die Zugangsdaten für entfernte Ziele sicher zusammen mit Ihrem Wiederherstellungs-Kit auf.

## Wiederherstellungs-Kit erzeugen und speichern

Kestic legt bereits beim Anlegen des ersten Backups ein Wiederherstellungs-Kit an; Sie können es später jederzeit neu erzeugen oder erneuern:

1. Öffnen Sie **Ziele**, wählen Sie Ihr Ziel und öffnen Sie unter **Sicherheit** den Punkt **Wiederherstellungs-Kit**.
2. Kestic erzeugt eine lange, zufällige **Wiederherstellungs-Passphrase**, fügt sie dem Repository als unabhängigen Schlüssel hinzu (`restic key add`) und prüft, ob der neue Schlüssel das Repository entsperrt.
3. Speichern Sie das Wiederherstellungs-Kit **außerhalb** dieses Computers auf einem der beiden Wege:
   - **Auf Wechselmedium speichern…:** Kestic erkennt angeschlossene USB-Sticks und Wechseldatenträger, schreibt `kestic-recovery-kit.txt` so, dass nur Ihr Benutzerkonto sie lesen kann (Dateirechte `0600`), **prüft die gespeicherte Datei durch Zurücklesen**, warnt, falls das gewählte Laufwerk innerhalb einer Backup-Quelle liegt, und erinnert an das sichere Auswerfen.
   - **Als Datei speichern…:** Speichern Sie die Kit-Datei in einem verschlüsselten Passwort-Manager, kopieren Sie sie auf ein anderes vertrauenswürdiges Gerät oder drucken Sie sie aus und verwahren Sie den Ausdruck sicher.

> Bewahren Sie Ihr einziges Wiederherstellungs-Kit niemals auf demselben Computer, auf demselben Backup-Laufwerk oder in demselben Repository auf, das es entsperrt.

<h2 id="test-recovery-kit">Wiederherstellungs-Kit prüfen und Erinnerungen einrichten</h2>

Sie können jederzeit zerstörungsfrei überprüfen, ob Ihr offline aufbewahrtes Wiederherstellungs-Kit noch lesbar ist und Ihr Repository entsperrt – ohne etwas am Ziel zu verändern und ohne die Passphrase zu speichern:

1. Öffnen Sie **Ziele → `<Ziel>` → Sicherheit → Wiederherstellungs-Kit**.
2. Klicken Sie auf **Wiederherstellungs-Kit prüfen…**, geben Sie die **Wiederherstellungs-Passphrase** aus Ihrem aufbewahrten Kit ein und klicken Sie auf **Kit prüfen**.
3. Kestic prüft mit `--no-lock`, dass die Passphrase genau den hinterlegten Wiederherstellungs-Schlüssel dieses Ziels entsperrt und die Snapshot-Metadaten lesen kann, und löscht die Passphrase anschließend sofort aus dem Speicher. Kestic unterscheidet dabei klar zwischen einem passenden Wiederherstellungs-Kit, einem anderen gültigen Passwort (etwa Ihrem alltäglichen Backup-Passwort) und einer falschen Passphrase und hält bei Erfolg das Datum **Zuletzt geprüft am `<Datum>`** fest.

**Optionale regelmäßige Erinnerung:** Öffnen Sie **☰ → Kestic einrichten…** und stellen Sie **Erinnerung zur Kit-Prüfung:** auf **Alle 6 Monate** oder **Alle 12 Monate** (Standard: **Aus**). Wurde ein Kit innerhalb dieses Zeitraums nicht geprüft, zeigt Kestic auf der **Übersicht** und auf der Seite **Wiederherstellungs-Kit** einen ruhigen Hinweis mit **Wiederherstellungs-Kit prüfen…** sowie **Später** (verschiebt die Erinnerung um **30 Tage**, ohne jemals Backups zu blockieren).

## Backup-Passwort ändern

Wenn Sie Ihr alltägliches **Backup-Passwort** ändern möchten (etwa weil jemand es gesehen haben könnte oder als regelmäßige Sicherheitsmaßnahme):

1. Öffnen Sie **Ziele**, wählen Sie Ihr Ziel und klicken Sie unter **Sicherheit** auf **Repo-Passwort ändern…**.
   *(Dies ändert das tatsächliche Passwort auf dem Backup-Ziel. Wenn Sie das Passwort bereits auf einem anderen Computer geändert haben und Kestic hier nur das neue Passwort mitteilen müssen, nutzen Sie stattdessen **Gespeichertes Passwort aktualisieren…** im Menü `⋮` des Ziels oder direkt auf der Übersichtskarte im Fehlerfall.)*
2. Geben Sie Ihr neues **Backup-Passwort** ein und klicken Sie auf **Passwort ändern**.
3. Kestic tauscht dabei nur das Schloss an Ihrem Backup aus – wie beim Wechsel eines Türschlosses, ohne dass etwas im Inneren umgeräumt wird. Das dauert nur wenige Sekunden und verschlüsselt oder überträgt Ihre Backup-Daten **nicht** neu. Damit Sie ein Stromausfall oder Verbindungsabbruch nie aussperren kann, arbeitet Kestic in sicheren Schritten:
   - fügt den neuen Alltagsschlüssel hinzu und prüft ihn (`restic key add`),
   - speichert das neue Passwort in Ihrem **Passwortspeicher** (KWallet / Secret Service) und liest es zur Prüfung zurück, und
   - entfernt anschließend erst den alten Alltagsschlüssel (`restic key remove`).

**Was gültig bleibt und was sich ändert:**

- Ihr offline gespeichertes **Wiederherstellungs-Kit bleibt gültig** – sein unabhängiger Schlüssel wird nicht angerührt.
- **Andere Computer**, die noch das alte Backup-Passwort verwenden, benötigen nach der Änderung **Gespeichertes Passwort aktualisieren…** (über das Menü `⋮` des Ziels oder die Übersichtskarte).
- **Ausstehende Entfernung des alten Schlüssels:** Schlägt das Entfernen des alten Schlüssels fehl (etwa wegen eines kurzen Verbindungsabbruchs oder eines Servers im Append-only-Modus), ist das neue Passwort bereits aktiv, und Kestic zeigt unter **Sicherheit** ein Warnbanner mit **Alten Schlüssel entfernen**, damit Sie den Schritt später abschließen können.

<h2 id="adopt-backups-on-a-new-computer">Backups auf einem neuen Computer übernehmen</h2>

Wenn Sie auf einen neuen Computer umziehen oder Ihr System neu installieren:

1. Installieren Sie Kestic auf dem neuen Computer.
2. Klicken Sie auf der Startseite auf **Bestehendes Backup verbinden…**. *(Ist in Kestic bereits ein anderes Backup angelegt? Öffnen Sie **Ziele → Ziel hinzufügen…**, geben Sie die Details Ihres Ziels ein und klicken Sie auf **Verbindung testen**, sodass Kestic das bestehende Repository automatisch erkennt. Im **Expertenmodus** können Sie auch direkt **Bestehendes Repository verbinden** wählen.)*
3. Wählen Sie Ihr USB-Laufwerk oder Ihren Ordner – oder geben Sie bei Server- oder Cloud-Zielen Adresse und Zugangsdaten (etwa REST-Anmeldung, S3-Schlüssel oder SSH-Schlüssel) ein.
4. Entsperren Sie das Repository:
   - **Mit Ihrem Wiederherstellungs-Kit:** Fügen Sie die **Wiederherstellungs-Passphrase** aus dem Kit ein und aktivieren Sie **Dies ist eine Wiederherstellungs-Passphrase**.
     - Im Normalfall (auf jedem Laufwerk oder Server, der Änderungen erlaubt) legt Kestic automatisch ein **neues alltägliches Backup-Passwort** an, fügt es dem Repository hinzu und speichert *dieses* Passwort in Ihrem **Passwortspeicher** (KWallet / Secret Service). Ihre **Wiederherstellungs-Passphrase** bleibt niemals auf dem Rechner gespeichert, und Ihr **Wiederherstellungs-Kit** bleibt als Ersatzschlüssel erhalten.
     - Findet Kestic ein älteres Backup-Passwort Ihres früheren Computers, bietet es **Altes Backup-Passwort entfernen?** an, damit Sie den Zugriff des alten Rechners sperren können (etwa nach Verlust oder Diebstahl) – oder behalten können, falls Sie den alten Rechner weiter nutzen.
     - Erlaubt das Ziel keine Änderungen (etwa ein schreibgeschütztes Laufwerk oder ein Server, der Änderungen blockiert), verbindet Kestic im Modus **Nur lesen**, damit Sie weiterhin durchsuchen und wiederherstellen können.
   - **Mit Ihrem bisherigen Backup-Passwort:** Geben Sie Ihr aktuelles **Backup-Passwort** direkt ein (**Dies ist eine Wiederherstellungs-Passphrase** bleibt deaktiviert), um es im **Passwortspeicher** (KWallet / Secret Service) zu sichern.
5. Öffnen Sie nach dem Verbinden **Ziele**, wählen Sie Ihr Ziel und klicken Sie unter **Weitere** auf **Backups von diesem Ziel übernehmen** (oder folgen Sie dem Hinweis auf der Übersicht).
6. Kestic liest die **Metadaten-Snapshots** (`kestic-meta:<backup-id>`, die nur Ihre Backup-Einstellungen enthalten – keine Passwörter oder Zugangsdaten) aus dem Repository ein und listet die gefundenen Backups auf. Markieren Sie die gewünschten Backups und klicken Sie auf **Ausgewählte übernehmen** → **Übernehmen**.

**Anderer Benutzername oder persönlicher Ordner auf dem neuen Computer:** Hat sich Ihr Benutzername oder Pfad zum persönlichen Ordner auf dem neuen Computer geändert (zum Beispiel von `/home/alice` auf `/home/alicia`), passt Kestic Ihre Backup-Quellordner und Ausschluss-Regeln innerhalb des persönlichen Ordners automatisch an den neuen Pfad an. Pfade außerhalb des persönlichen Ordners bleiben unverändert zur Prüfung erhalten.

Sie können nun sofort Dateien wiederherstellen oder geplante Backups nahtlos auf dem neuen Computer fortsetzen.

<h2 id="terminal-use-alongside-kestic">Nutzung im Terminal neben Kestic</h2>

*Optional – im Alltag benötigen Sie für Kestic nie ein Terminal.*

Wenn Kestic installiert ist und Sie `restic`-Befehle direkt im Terminal ausführen möchten (etwa `restic stats`, `restic mount` oder eine spezielle `restic`-Option):

1. Öffnen Sie **Ziele**, wählen Sie Ihr Ziel, öffnen Sie das Menü `⋮` und wählen Sie **Shell-Umgebung kopieren**.
2. Öffnen Sie ein frisches Terminalfenster und fügen Sie die kopierten Zeilen ein.

Kestic kopiert eine `unset -v`-Zeile (um kollidierende Variablen aus Ihrer Shell zu entfernen), gefolgt von `export RESTIC_REPOSITORY=…`, `export RESTIC_PASSWORD_COMMAND='kestic secret get <id>'` und eventuellen Backend-Variablen. Ihr Passwort wird bei Bedarf über `kestic secret get` aus KWallet / Secret Service gelesen und niemals im Klartext eingefügt. Da dies `kestic secret get` nutzt, setzt **Shell-Umgebung kopieren** ein installiertes Kestic auf dem Rechner voraus.

<h2 id="emergency-access-without-kestic">Notfallzugriff ohne Kestic</h2>

Ist Kestic **nicht installiert** (etwa auf einem Rettungs-USB-Stick, einem Server, unter macOS oder Windows), öffnen Sie Ihr Repository jederzeit direkt mit reinem `restic` und Ihrem **Wiederherstellungs-Kit**:

1. Installieren Sie [restic](https://restic.net/) (`0.18.0` oder neuer empfohlen).
2. Setzen Sie gegebenenfalls die für Ihren Speicher nötigen Zugangsdaten (etwa `AWS_ACCESS_KEY_ID` und `AWS_SECRET_ACCESS_KEY` für S3 oder Ihren SSH-Schlüssel für SFTP).
3. Listen Sie die Snapshots mit der im Wiederherstellungs-Kit gedruckten Repository-URL auf und geben Sie bei der Abfrage Ihre **Wiederherstellungs-Passphrase** ein:

```bash
restic -r <repository-url> snapshots
```

4. Wählen Sie eine **Daten-Snapshot-ID** mit dem Tag `kestic:<backup-id>` – **überspringen** Sie die kleinen Metadaten-Snapshots mit dem Tag `kestic-meta:<backup-id>` (sie enthalten nur Kestic-Einstellungen, keine Nutzdaten) – und stellen Sie ihn wieder her:

```bash
restic -r <repository-url> restore <snapshot-id> --target ./restored-files
# Oder den neuesten Snapshot eines bestimmten Kestic-Backups wiederherstellen:
restic -r <repository-url> restore latest --tag kestic:<backup-id> --target ./restored-files
```

Alle Einzelheiten zur Wiederherstellung auf der Befehlszeile finden Sie in der [offiziellen restic-Dokumentation zur Wiederherstellung](https://restic.readthedocs.io/en/stable/050_restore.html).
