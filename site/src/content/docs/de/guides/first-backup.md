---
title: Erstes Backup anlegen
description: Schritt-für-Schritt-Anleitung zum Bereitstellen von restic, zum Anlegen Ihres ersten verschlüsselten Backups, zum Sichern des Wiederherstellungs-Kits und zur Prüfung des Laufs.
section: guides
order: 20
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

Kestic führt Sie von der frischen Installation bis zum ersten verschlüsselten Backup und Wiederherstellungs-Kit in einem geführten Ablauf – ganz ohne Terminalbefehle. Über fünf kurze Schritte hinweg müssen Sie im Grunde nur zwei Dinge festlegen: **wo Ihr Backup liegen soll** und ein **Backup-Passwort** – für alles Übrige bereitet Kestic sichere Voreinstellungen vor.

## Bevor Sie beginnen

- **Ziel für das Backup wählen:** Für die meisten Nutzer ist ein **externes USB-Laufwerk** der einfachste Einstieg; ein Heimnetzwerk-Laufwerk (NAS) oder Cloud-Speicher bietet sich an, wenn Sie zusätzlich eine Kopie außer Haus wünschen. Ein Backup nur in einen Ordner auf derselben internen Festplatte schützt zwar vor versehentlichem Löschen, hilft aber nicht bei einem Defekt der Platte oder Diebstahl des Rechners.
- **restic prüfen (automatisch beim ersten Start):** Beim Öffnen prüft Kestic, ob **restic 0.18.0 oder neuer** (das von Kestic genutzte Sicherungsprogramm) auf Ihrem System installiert ist. Fehlt es oder ist es zu alt, erscheint auf der Startseite direkt ein Hinweis zum Herunterladen der offiziellen Ausgabe (**Von Kestic verwaltet**) – klicken Sie auf **restic herunterladen**, und Kestic lädt sie herunter und prüft automatisch die digitale Signatur sowie die Prüfsumme, um sicherzustellen, dass die Datei echt und unverändert ist. Sie können die restic-Quelle später jederzeit unter **☰ → Kestic einrichten…** umstellen.

Wenn Sie bereit sind, klicken Sie auf der Startseite auf **Erstes Backup anlegen…**, um den Assistenten in fünf Schritten zu starten.

## 1. Auswählen, was gesichert wird

- Standardmäßig sichert Kestic Ihren **persönlichen Ordner** und überspringt vorübergehende Daten (**Zwischenspeicher** wie Programm-Caches in `.cache` im persönlichen Ordner und Standard-Cache-Ordner, **Downloads**, **Papierkorb** sowie andere eingehängte Laufwerke).
- Klicken Sie auf **Anderen Ordner wählen…**, wenn Sie stattdessen einen anderen Ordner sichern möchten.
- **Hinweis zu Downloads:** Ihr Ordner **Downloads** wird standardmäßig übersprungen. Wenn dort wichtige Dateien liegen, können Sie die ausgeschlossenen Ordner in Schritt 5 (oder später jederzeit unter **Backup → Ausschluss-Regeln**) anpassen.

## 2. Ziel-Art wählen

Legen Sie fest, wo Ihre verschlüsselten Backups gespeichert werden – **Externes Laufwerk / USB** ist der einfachste Einstieg, daneben stehen **Ordner / anderer Datenträger**, **NAS / Server per SSH**, **REST-Server**, **Cloud-Speicher** und **Cloud-Dienste über rclone** zur Wahl. Konkrete Beispiele zum Anlegen für jede Art finden Sie unter [Ziele](./destinations.md).

## 3. Ziel-Details eingeben und Verbindung testen

1. Vergeben Sie einen verständlichen Namen und wählen Sie Ihr Laufwerk, den Ordner oder die Serverdaten (sowie etwaige Server- oder Cloud-Zugangsdaten bei einem entfernten Ziel).
2. Klicken Sie auf **Verbindung testen** (oder **Weiter**), damit Kestic prüfen kann, ob das Ziel erreichbar ist.

## 4. Backup-Passwort festlegen und Wiederherstellungs-Kit speichern

1. Geben Sie ein starkes **Backup-Passwort** ein und bestätigen Sie es. Es verschlüsselt Ihr Backup und wird sicher im Passwortdienst von KDE (**KWallet** / Secret Service) gespeichert, damit automatische Backups ohne ständige Passwortabfrage laufen können.
   - Passwörter dürfen nicht mit einem Leerzeichen beginnen oder enden und keine unsichtbaren Zeichen (wie Tabulatoren oder Zeilenumbrüche) enthalten, damit das gespeicherte Passwort im Ernstfall exakt dem entspricht, was `restic` bei einer manuellen Wiederherstellung erwartet.
2. Speichern Sie noch im selben Schritt Ihr **Wiederherstellungs-Kit**. Da Ihr alltägliches **Backup-Passwort** in KWallet auf *diesem* Computer liegt, legt Kestic einen getrennten Ersatzschlüssel an – Ihr **Wiederherstellungs-Kit** –, damit Sie Ihre Backups auch bei Verlust oder Plattenschaden dieses Rechners wieder entsperren können:
   - **Auf Wechselmedium speichern…:** Speichert das Kit auf einem separaten USB-Stick, prüft die Datei durch Zurücklesen und erinnert Sie daran, das Laufwerk sicher auszuwerfen.
   - **Als Datei speichern…:** Speichert die Kit-Datei, damit Sie sie in einem Passwort-Manager ablegen, auf ein anderes Gerät kopieren oder auf Papier ausdrucken und sicher aufbewahren können.
3. Bestätigen Sie, dass Sie das Wiederherstellungs-Kit sicher abgelegt haben, bevor Sie auf **Weiter** klicken. Alle Einzelheiten finden Sie unter [Auf neuen Computer umziehen & Wiederherstellungs-Kit](./new-computer.md).

> **Wichtig:**
>
> - Wenn Sie **beides** verlieren – sowohl Ihr **Backup-Passwort** als auch Ihr **Wiederherstellungs-Kit** –, lassen sich Ihre Backups **nicht mehr entschlüsseln**.
> - Bewahren Sie Ihr einziges Wiederherstellungs-Kit niemals auf demselben Computer oder auf demselben Backup-Laufwerk auf, das es entsperrt.
> - Bei einem Server- oder Cloud-Ziel sichern Sie die zugehörigen Zugangsdaten (Server-Passwort, S3-Schlüssel oder SSH-Schlüssel) zusammen mit Ihrem Wiederherstellungs-Kit – sie sind **nicht** in der Kit-Datei gespeichert.

## 5. Voreinstellungen prüfen und erstes Backup starten

Prüfen Sie den Schritt **Zusammenfassung**, bevor etwas kopiert wird:

- **Geschätzte Größe:** Kestic ermittelt vorab, wie viele Dateien und wie viel Speicherplatz Ihr erstes Backup umfasst.
- **Nicht gesichert:** Zeigt die übersprungenen Ordner (**Downloads**, **Papierkorb**, **Zwischenspeicher**). Über **Ändern…** bearbeiten Sie die ausgeschlossenen Ordner und [Ausschluss-Regeln](./exclude-rules.md) direkt hier.
- **Standardwerte:**
  - **Zeitplan:** Täglich um **12:00** (holt versäumte Läufe automatisch nach, wenn der Computer im Ruhezustand oder ausgeschaltet war).
  - **Laufbedingungen:** Auf Laptops warten automatische Backups auf **Netzstrom** (und bei entfernten Zielen auf eine Netzwerkverbindung).
  - **Aufbewahrung:** Vorlage **Standard** – behält **7 tägliche, 4 wöchentliche und 12 monatliche** Snapshots.
  - **Ausschlüsse & Wartung:** **Zwischenspeicher**, **Papierkorb** und **Downloads** sind standardmäßig ausgeschlossen, ebenso **Nur dieses Dateisystem**; wöchentliches **Aufräumen** und monatliches **Prüfen** am Ziel laufen automatisch.

Alle diese Einstellungen lassen sich später jederzeit unter [Zeitplan und Aufbewahrung](./schedule-and-retention.md) ändern. Klicken Sie auf **Jetzt sichern**, um das Repository anzulegen und Ihr erstes verschlüsseltes Backup sofort zu starten (oder auf **Speichern, später sichern**, um die Einstellungen ohne sofortigen Lauf zu speichern).

## Was nach dem ersten Backup geschieht

- **Fortschritt und laufende Fehlerzahl verfolgen:** Kestic zeigt den Fortschritt in der Anwendung, im **Systemabschnitt** sowie in der **Fortschrittsanzeige** von KDE Plasma (Benachrichtigungsbereich). Kann `restic` während eines laufenden Backups einzelne Dateien nicht lesen, erscheint direkt neben dem Fortschritt eine laufende Fehlerzahl (`· 1 Fehler` / `· N Fehler`), sodass Sie Probleme sofort bemerken, ohne auf das Ende des Laufs warten zu müssen. Das erste Backup kopiert alle ausgewählten Dateien; spätere Backups laufen deutlich schneller, weil restic nur Änderungen überträgt.
- **Ehrlicher Gesamtstatus & Systemabschnitt:** Die Überschrift auf der **Übersicht** und der **Systemabschnitt** zeigen sowohl den Zustand Ihrer Backups als auch den Zustand Ihrer Ziele. Selbst wenn alle Backups aktuell oder auf **Nur manuell** eingestellt sind, meldet Kestic Zielprobleme wie ein abgelehntes gespeichertes Passwort, eine veraltete Sperre oder eine fehlgeschlagene Wartung bzw. Integritätsprüfung direkt als Warnhinweis (zum Beispiel *1 Ziel hat ein Problem*), sodass Sie sofort darauf aufmerksam werden.
- **Externes USB-Laufwerk sicher entfernen:** Solange ein Backup auf ein externes USB-Laufwerk läuft, schützt Kestic das Laufwerk vor versehentlichem Auswerfen. Sobald alle Läufe auf dem Laufwerk beendet sind, meldet eine Desktop-Benachrichtigung, dass Sie das Laufwerk jetzt entfernen können, und bietet direkt **Sicher entfernen** an – ebenso wie die Übersichtskarte, die Backup-Details und die Ziel-Details (hängt die Partition sauber aus, sperrt gegebenenfalls LUKS und schaltet das Laufwerk ab bzw. wirft es aus, wenn keine anderen Partitionen mehr eingehängt sind).
- **Fenster sicher schließen:** Das Schließen des Kestic-Hauptfensters (`×`, `Ctrl+W` oder `Ctrl+Q`) beendet **keine** Backups. Der **Hintergrunddienst** (`kestic daemon`) führt geplante Backups weiter aus und bleibt über das Symbol im **Systemabschnitt** (neben der Uhr) erreichbar – ein Linksklick auf das Symbol blendet das Fenster ein oder aus. Um den Hintergrunddienst vollständig zu beenden, klicken Sie mit der rechten Maustaste auf das Symbol im **Systemabschnitt** und wählen **Kestic beenden…**.
- **Läufe und Befehle einsehen:** Öffnen Sie **Verlauf**, um jeden Lauf zu prüfen (mit Filtern nach Backup, **Probleme** und **Wartung**) – der Reiter **Ergebnis** zeigt Dateianzahl und Datenmenge, **Protokoll** bietet lesbare Einträge mit Filtern und `Ctrl+F`-Suche, und **Befehle** (oder **Befehl anzeigen** in `⋮`-Menüs) zeigt den exakten `restic`-Befehl. Mit `Ctrl+R` oder `F5` aktualisieren Sie jederzeit die aktive Ansicht.
- **Automatische Updates in KDE Discover:** Wenn Sie bei der Installation die Update-Quelle von Kestic aktiviert haben, erscheinen künftige Aktualisierungen automatisch in **KDE Discover** und Ihren normalen System-Updates (Kestic sucht nicht selbstständig im Hintergrund nach Updates). Einzelheiten finden Sie unter [Häufige Fragen](../faq.md#how-do-i-keep-kestic-up-to-date).
