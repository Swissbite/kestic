---
title: Eigener Server mit eigenem Zertifikat
description: Einem selbst signierten Zertifikat oder einer privaten Zertifizierungsstelle systemweit vertrauen, damit Kestic sich mit Ihrem HTTPS-rest-server verbinden kann.
section: guides
order: 27
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

*Anleitung für Fortgeschrittene – nur erforderlich, wenn Sie einen eigenen HTTPS-`rest-server` mit einem selbst signierten Zertifikat oder einer privaten Zertifizierungsstelle (CA) betreiben. Sie können diese Seite überspringen, wenn Sie auf ein USB-Laufwerk, einen lokalen Ordner, per SFTP oder in den Cloud-Speicher sichern.*

Wenn Sie einen eigenen `rest-server` über HTTPS mit einem selbst signierten Zertifikat oder einer privaten Zertifizierungsstelle (CA) betreiben, lehnt `restic` die Verbindung mit `x509: certificate signed by unknown authority` ab, bis Ihr Betriebssystem dieser CA vertraut.

> Kestic besitzt in der aktuellen Version kein eigenes Feld für CA-Zertifikate oder Client-Zertifikate pro Ziel. Stattdessen verwendet Kestic den Zertifikatsspeicher Ihres Systems.

## Vor der Installation: SAN-Erweiterung prüfen

Da `restic` die TLS-Bibliothek von Go verwendet, muss Ihr Server-Zertifikat den Hostnamen oder die IP-Adresse des Servers in einer **Subject Alternative Name (SAN)**-Erweiterung aufführen (`DNS:backup.local` oder `IP:192.168.1.10`) – steht der Hostname nur im veralteten Common-Name-Feld (`CN`), wird das Zertifikat selbst dann abgelehnt, wenn die CA installiert ist.

## CA-Zertifikat systemweit installieren

Unter Debian, Ubuntu, TUXEDO OS und abgeleiteten Systemen:

1. Beschaffen Sie Ihr CA-Zertifikat im PEM-Format und speichern Sie es mit der Dateiendung `.crt` (zum Beispiel `meine-backup-ca.crt`).
2. Kopieren Sie das Zertifikat nach `/usr/local/share/ca-certificates/`:

    ```bash
    sudo cp meine-backup-ca.crt /usr/local/share/ca-certificates/
    ```

3. Aktualisieren Sie den Zertifikatsspeicher des Systems:

    ```bash
    sudo update-ca-certificates
    ```

4. Kehren Sie zu Kestic zurück und klicken Sie bei Ihrem Ziel auf **Verbindung testen**.

Nach Abschluss von `sudo update-ca-certificates` ist kein Neustart von Kestic oder des Hintergrunddienstes nötig – jeder neue `restic`-Aufruf liest sofort den aktualisierten Zertifikatsspeicher. Ist das Zertifikat vertrauenswürdig und enthält eine passende SAN-Angabe, gelingt **Verbindung testen** unmittelbar. Siehe auch [Fehlerbehebung: Serverzertifikat nicht vertrauenswürdig](../troubleshooting/index.md#certificate_untrusted).
