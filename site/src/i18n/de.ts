// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import { DE_SHARED_CHROME } from "./shared-chrome.ts";
import type { ShowcaseTexts } from "./types.ts";

const REPO_URL = "https://github.com/Swissbite/kestic";

// Standard German (`de`) showcase copy. `de-ch` is derived at build time via `toSwissGermanText`.
export const DE_SHOWCASE: ShowcaseTexts = {
  ...DE_SHARED_CHROME,
  ogLocale: "de_DE",
  pageTitle: "Kestic: ruhige restic-Backups für KDE Plasma",
  pageDescription:
    "Eine native KDE-Plasma-App für verschlüsselte restic-Backups. In fünf Schritten angelegt, automatische Zeitpläne im Hintergrund, Vorschau vor dem Überschreiben, Offline-Wiederherstellungs-Kits und echte restic-Befehle darunter.",
  externalLinkSuffix: "öffnet in neuem Tab",
  pageNavLabel: "Auf dieser Seite",
  windowFrame: {
    enlargeLabel: "Vergrößern",
    enlargeAriaPrefix: "Screenshot vergrößern",
  },
  lightbox: {
    close: "Schließen",
    previous: "Vorheriger Screenshot",
    next: "Nächster Screenshot",
    fullSize: "Originalgröße",
  },
  header: {
    homeAriaLabel: "Kestic-Startseite",
    navAriaLabel: "Bereiche",
    features: "Funktionen",
    plainRestic: "Echtes restic",
    install: "Installieren",
    handbook: "Handbuch",
    github: "GitHub",
  },
  nav: {
    intro: "Kestic",
    features: "Backups im Alltag",
    how: "Echtes restic",
    trust: "Sicherheit & Grenzen",
    install: "Installieren",
    status: "Stand",
  },
  hero: {
    eyebrow: "Plasma 6 · Kirigami · Echtes restic · GPLv3+",
    title: "Mit restic sichern, ohne Terminal.",
    lede: "Eine native KDE-Plasma-App für verschlüsselte Backups mit {restic}. Sie wählen aus, was gesichert wird und wohin – Kestic führt Zeitpläne im Hintergrund aus, prüft Überschreibungen vor dem Wiederherstellen und zeigt jeden restic-Befehl.",
    downloadRelease: "{tag} herunterladen (.deb, amd64)",
    installButton: "Installieren",
    handbookButton: "Handbuch",
    sourceButton: "Quelltext auf GitHub",
  },
  features: {
    title: "Backups im Alltag",
    subtitle:
      "Vom ersten Backup bis zur Wiederherstellung auf einem neuen Computer – entwickelt für Plasma, auf Deutsch und Englisch.",
    chapters: [
      {
        id: "setup",
        short: "Anlegen",
        title: "In fünf Schritten angelegt",
        lede: "Von der Installation zum ersten verschlüsselten Backup in fünf geführten Schritten.",
        essentials: [
          {
            term: "Sinnvolle Standardwerte",
            text: "Sichert Ihren persönlichen Ordner täglich um 12:00 Uhr – behält 7 tägliche, 4 wöchentliche und 12 monatliche Snapshots – und überspringt Caches, Papierkorb, Downloads und andere Dateisysteme.",
          },
          {
            term: "Größenschätzung vorab",
            text: "Ein Trockenlauf schätzt vor dem ersten Schreiben ab, wie viele Dateien und Bytes Ihr erstes Backup umfasst.",
          },
          {
            term: "Eingebauter restic-Download",
            text: "Kein restic 0.18+ installiert? Kestic lädt die offizielle restic-Version herunter und prüft PGP-Signatur und SHA-256-Prüfsumme.",
          },
        ],
        details: {
          summary: "Mehr: Ausschluss-Regeln, Quellenprüfungen und Metadaten",
          items: [
            {
              term: "Flexible Ausschluss-Regeln",
              text: "Schließen Sie weitere Ordner, Cache-Verzeichnisse (--exclude-caches), den Papierkorb oder Dateien ab einer Größenobergrenze aus – mit laufender Regelprüfung, Schnellkorrekturen, Ordnerübernahme aus Expertenregeln sowie Bereinigung fehlender Ordner.",
            },
            {
              term: "Sicherheitsprüfungen für Quellen",
              text: "Erkennt überlappende Quellen auf demselben Ziel, schließt ein Repository in der eigenen Quelle automatisch aus und wartet, bis ein externes Quell-Laufwerk angeschlossen ist.",
            },
            {
              term: "Verschlüsselter Metadaten-Snapshot",
              text: "Jedes Backup schreibt einen kleinen JSON-Metadaten-Snapshot (kestic-meta:<id>, ohne Passwörter oder Zugangsdaten) ins Repository, damit ein anderer Rechner Ihre Backups später übernehmen kann.",
            },
          ],
        },
        shotId: "setup",
      },
      {
        id: "automate",
        short: "Automatisieren",
        title: "Läuft selbstständig",
        lede: "Ein Hintergrunddienst startet mit Plasma und sichert auch bei geschlossenem Fenster.",
        essentials: [
          {
            term: "Zeitpläne und Laufbedingungen",
            text: "Läuft stündlich, täglich, an ausgewählten Wochentagen, alle paar Tage oder beim Einstecken eines USB-Laufwerks – optional nur bei Netzstrom, ungetakteter Verbindung und erlaubtem WLAN. Verpasste Läufe werden nach Ruhezustand oder Ausschalten nachgeholt.",
          },
          {
            term: "Aufbewahrungs-Zeitleiste",
            text: "Behalten Sie Snapshots nach Anzahl oder Zeitraum, sehen Sie, welche Regel jeden Snapshot erhält, und prüfen Sie Entfernungen vorab in der Vorschau.",
          },
          {
            term: "Logs, Fehlerzahl & Wartung",
            text: "Sehen Sie laufende Fehlerzahlen direkt im Fenster und in Plasma-Benachrichtigungen, filtern Sie Lauf-Logs nach Warnungen oder Fehlern und führen Sie Aufräumen (prune) sowie Prüfen (check) nach Zeitplan oder bei Bedarf sofort aus.",
          },
        ],
        details: {
          summary: "Mehr: Pausieren, Wiederholungen und Laptop-Ruhezustand",
          items: [
            {
              term: "Pausieren & manueller Start",
              text: "Pausieren Sie Zeitpläne vorübergehend (für eine Stunde, bis morgen oder bis Sie sie fortsetzen), während manuelle Läufe verfügbar bleiben, und erreichen Sie Kestic über den Systemabschnitt.",
            },
            {
              term: "Wiederholungen, Überfällig-Hinweise & USB-Laufwerke",
              text: "Nicht erreichbare Ziele werden automatisch erneut versucht. Verpasste Netzwerk- oder lokale Zeitpläne lösen eine bleibende Plasma-Benachrichtigung aus, sobald ein Backup überfällig wird, während nicht eingesteckte externe USB-Laufwerke ruhig bleiben („Laufwerk nicht eingesteckt“) und stattdessen eine sanfte Erinnerung zeigen (Standard: 14 Tage).",
            },
            {
              term: "Ruhezustand & Stromversorgung",
              text: "Verhindert automatischen Ruhezustand während eines laufenden Backups, unterbricht beim Zuklappen sauber, damit restic seine Sperre freigibt, und führt geplante Wartung nur bei Netzstrom und ungetakteter Verbindung aus.",
            },
          ],
        },
        shotId: "automate",
        reverse: true,
      },
      {
        id: "restore",
        short: "Snapshots",
        title: "Eine Datei wiederherstellen – oder einen neuen Rechner",
        lede: "Holen Sie einzelne Dateien zurück, ohne den Rest anzurühren, oder bringen Sie Ihre Backups auf ein neues System.",
        essentials: [
          {
            term: "Durchsuchen, suchen, vergleichen und einhängen",
            text: "Durchsuchen Sie Snapshots Ordner für Ordner, hängen Sie sie schreibgeschützt in Dolphin ein (restic mount über FUSE), suchen Sie über Snapshots hinweg nach Namen, vergleichen Sie zwei Snapshots oder löschen Sie ausgewählte Snapshots nach der Vorschau.",
          },
          {
            term: "Sichere Überschreibungs-Vorschau",
            text: "Dateien landen standardmäßig in einem neuen Ordner; beim Wiederherstellen am Originalort zeigt Kestic vorab alle Überschreibungen.",
          },
          {
            term: "Wiederherstellungs-Kit und neuer Computer",
            text: "Jedes neue Ziel erhält eine eigene, besonders lange Wiederherstellungs-Passphrase (mindestens 128 Bit) zur Offline-Aufbewahrung (speicherbar als Datei oder auf Wechseldatenträger mit Rücklese-Prüfung, jederzeit prüfbar über „Wiederherstellungs-Kit prüfen…“ samt optionaler Erinnerung). Auf einem neuen Rechner verbinden Sie das Ziel, um Dateien wiederherzustellen oder Ihre Backups zu übernehmen.",
          },
        ],
        details: {
          summary: "Mehr: Konfliktmodi, Kit-Export und Wiederherstellung aus dem Systemabschnitt",
          items: [
            {
              term: "Klare Konfliktmodi",
              text: "Jede Wiederherstellung übergibt --overwrite (never, if-newer, if-changed oder always) nach der Vorschau betroffener Dateien, und persönliche Ordner eines anderen Benutzernamens werden am Originalort automatisch auf Ihren eigenen persönlichen Ordner umgeleitet.",
            },
            {
              term: "Schutz für Offline-Kit-Dateien",
              text: "Exportierte Textdateien des Wiederherstellungs-Kits erhalten reine Eigentümer-Rechte (0600), überschreiben nie eine bestehende Datei und warnen, falls sie innerhalb eines Backup-Quellordners gespeichert werden.",
            },
            {
              term: "Systemabschnitt & Einstieg auf neuem System",
              text: "„Dateien wiederherstellen…“ funktioniert direkt aus dem Systemabschnitt – selbst auf einer frischen Installation ohne angelegtes Ziel, mit geführtem Verbinden eines bestehenden Repositorys.",
            },
          ],
        },
        shotId: "restore",
      },
      {
        id: "destinations",
        short: "Ziele",
        title: "Laufwerke, Server oder Cloud",
        lede: "Sichern Sie auf ein lokales Laufwerk, Ihren eigenen Server oder in die Cloud – Backup-Passwörter und Server- und Cloud-Zugangsdaten bleiben in KWallet (oder jedem Secret-Service-Passwortspeicher wie KeePassXC), nie im Klartext in Konfigurationsdateien.",
        essentials: [
          {
            term: "Lokal, Server und Cloud",
            text: "USB-Laufwerke, lokale Ordner, SFTP mit Host-Schlüsselprüfung, REST, S3, Backblaze B2, Azure, Google Cloud, Swift und rclone-Remotes.",
          },
          {
            term: "Passwortspeicher und saubere Trennung",
            text: "Backup-Passwörter und Server- und Cloud-Zugangsdaten bleiben verschlüsselt in KWallet oder einem Secret-Service-Passwortspeicher – nie in Konfigurationsdateien oder Befehlsargumenten. SFTP nutzt Ihre SSH-Schlüssel oder den ssh-agent, und Kestic entfernt vorhandene Cloud-Umgebungsvariablen aus Ihrer Sitzung, damit Ziele ausschließlich ihre eigenen hinterlegten Zugangsdaten verwenden.",
          },
          {
            term: "Flexibles, geprüftes restic",
            text: "Nutzen Sie System-restic, einen eigenen Pfad oder eine von Kestic verwaltete Version – per PGP-Signatur und SHA-256 geprüft und nie während eines laufenden Laufs ausgetauscht.",
          },
        ],
        details: {
          summary: "Mehr: Hilfsprogramme, Ziel-Umzug und veraltete Sperren",
          items: [
            {
              term: "Hinweise zu Hilfspaketen",
              text: "Backends, die ein externes Programm benötigen (wie rclone), nennen das zu installierende Debian-Paket und lassen Sie direkt im Formular erneut prüfen, ohne Eingaben zu verlieren.",
            },
            {
              term: "Prüfung der Repository-ID",
              text: "Beim Bearbeiten oder Umziehen eines Ziels auf eine neue Adresse oder einen neuen Pfad prüft Kestic vor dem Speichern, ob die Repository-ID übereinstimmt, damit zwei Repositories nie versehentlich vermischt werden.",
            },
            {
              term: "Sicheres Aufheben lokaler Sperren",
              text: "Hebt veraltete Sperren abgestürzter lokaler Prozesse auf diesem Rechner auf („Sperre aufheben…“ / restic unlock), verweigert das Aufheben aber bei aktiven lokalen Läufen oder Sperren eines anderen Hosts.",
            },
          ],
        },
        shotId: "destinations",
        reverse: true,
      },
    ],
  },
  how: {
    title: "Echtes restic darunter",
    subtitle:
      "Jede Aktion führt direkt restic aus. Nutzen Sie {showCommand}, um ihn einzusehen, oder {copyShell} an einem Ziel, um restic im Terminal auszuführen, ohne Passwörter offenzulegen.",
    showCommand: "Befehl anzeigen",
    copyShellEnvironment: "Shell-Umgebung kopieren",
    commandAriaLabel: "Beispiel eines von Kestic ausgeführten restic-Befehls",
    commandComment: '# Was „Jetzt sichern“ ausführt, so wie „Befehl anzeigen“ es darstellt',
    note: "restic holt sich das Backup-Passwort bei Bedarf über {envVar} aus KWallet (Secret Service) – niemals über Befehlszeilen-Optionen.",
    powerPoints: [
      {
        term: "Expertenmodus",
        text: "Direkte restic-Ausschlussmuster mit Warnungen und Ein-Klick-Korrekturen für wirkungslose Negationen, fehlendes $ vor HOME/… sowie doppelte oder überflüssige Regeln (plus Übernahme verankerter Ordner und Bereinigung nicht mehr vorhandener Ordner), Groß-/Kleinschreibung ignorierender Abgleich (--iexclude-file), Markierungsdateien, rohe JSON-Log-Hinweise, restic-Begriffe sowie IDs und Tags.",
      },
      {
        term: "Bestehende Repositories",
        text: "Verbinden Sie bestehende restic-Repositories; nicht zugeordnete und verwaiste Snapshots lassen sich schreibgeschützt durchsuchen, einhängen und wiederherstellen oder über optionale Bereinigung nicht zugeordneter Snapshots auf dem Ziel und den geführten Dialog zur Bereinigung fremder Snapshots aufräumen.",
      },
      {
        term: "Handbuch, Diagnose & CLI",
        text: "Drücken Sie überall F1 für das eingebaute Offline- und Online-Handbuch auf Deutsch, Schweizerdeutsch und Englisch, exportieren Sie bereinigte Diagnosepakete oder nutzen Sie kestic --help sowie die lokalisierte Manpage man kestic.",
      },
    ],
    architectureSummary: "Wie die Teile zusammenwirken",
    architectureAriaLabel: "Wie die Teile zusammenwirken",
    flowSteps: [
      {
        badge: "App",
        title: "Kestic",
        description: "Kirigami-Fenster für Einstieg, Status, Verlauf und Wiederherstellung.",
      },
      {
        badge: "D-Bus",
        title: "Hintergrunddienst",
        description:
          "Führt geplante Backups in Ihrer Plasma-Sitzung aus – ohne Root-Rechte, ohne systemd-Timer.",
      },
      {
        badge: "Prozess",
        title: "restic",
        description:
          "Version 0.18.0 oder neuer (System oder von Kestic verwaltet) übernimmt Verschlüsselung und Übertragung.",
      },
      {
        badge: "Repository",
        title: "Ziel",
        description: "Standard-restic-Repository, jederzeit auch ohne Kestic lesbar.",
      },
    ],
  },
  trust: {
    title: "Für Nachvollziehbarkeit gebaut",
    subtitle: "Dokumentierte Sicherheitsgrenzen, native Barrierefreiheit und klare aktuelle Grenzen.",
    cards: [
      {
        title: "Sicherheit & Bedrohungsmodell",
        text: "Offline-Wiederherstellungs-Kit (mindestens 128 Bit), gestaffelter Schlüsselwechsel mit Prüfung vor dem Entfernen alter Schlüssel, geprüfte SFTP-Host-Schlüssel und keine Geheimnisse in Konfiguration, Logs oder Befehlsargumenten.",
        label: "Sicherheitsübersicht & Bedrohungsmodell (Englisch)",
        href: `${REPO_URL}/blob/main/README.md#security-and-threat-model`,
      },
      {
        title: "Tastatur & Screenreader",
        text: "Vollständige Tastaturbedienung, Screenreader-Beschriftungen (Orca) und Farben aus Ihrem Plasma-Design.",
        label: "Erklärung zur Barrierefreiheit (Englisch)",
        href: `${REPO_URL}/blob/main/ACCESSIBILITY.md`,
      },
      {
        title: "Lizenz & aktuelle Grenzen",
        text: "GPL-3.0-or-later, REUSE-konform. Ziele, die nur Anhängen erlauben (immutable), werden in v0.10.3 nicht unterstützt.",
        label: "Bekannte Einschränkungen (Englisch)",
        href: `${REPO_URL}/blob/main/README.md#known-limitations`,
      },
    ],
  },
  install: {
    title: "Installieren",
    releaseLead:
      "Laden Sie {tag} herunter und installieren Sie es mit apt, oder bauen Sie das Debian-Paket aus dem Quelltext.",
    fallbackLead:
      "Laden Sie ein fertiges Debian-Paket von {releases} herunter, oder bauen Sie es aus dem Quelltext.",
    fallbackLeadLink: "GitHub Releases",
    requirements: {
      systemLabel: "System",
      systemValue: "Debian- oder Ubuntu-basiert, amd64. Getestet auf TUXEDO OS 24.04.",
      desktopLabel: "Desktop",
      desktopValue: "Plasma 6 mit KDE Frameworks ≥ 6.24 und Qt ≥ 6.10.",
      resticLabel: "restic",
      resticValue: "0.18.0 oder neuer vom System, oder von Kestic heruntergeladen und geprüft.",
    },
    downloadCommandsAriaLabel: "Befehle zum Herunterladen und Installieren von Kestic",
    buildCommandsAriaLabel: "Befehle zum Bauen und Installieren von Kestic",
    discoverNote:
      "Oder öffnen Sie die {deb}-Datei in Discover und starten Sie Kestic anschließend aus dem Anwendungsmenü.",
    buildGuide: "Bau-Anleitung (Englisch)",
    handbook: "Handbuch",
    aptHeading: "Automatische Updates über APT & KDE Discover:",
    aptBody:
      "Die Installation des .deb-Pakets richtet auf Wunsch automatisch die offizielle signierte APT-Paketquelle ({aptUrl}, Schlüssel {keyring}) ein, sodass apt und KDE Discover künftige Aktualisierungen und vollständige AppStream-Metadaten automatisch liefern.",
  },
  status: {
    title: "Release {tag}",
    releaseHighlights: "Highlights von {tag} (Englisch)",
    onlineHandbook: "Online-Handbuch",
    openMilestones: "Offene Meilensteine (Englisch)",
    releaseHistorySummary: "Release-Verlauf",
    fallback: {
      title: "Releases",
      summary: "Alle veröffentlichten Kestic-Releases auf GitHub.",
      releaseHighlights: "Alle Releases auf GitHub",
    },
    releases: {
      "v0.9.0": {
        summary:
          "Sprachen & deutsches Handbuch: vollständige deutsche Desktop-Übersetzung samt automatischen Varianten für die Schweiz und Liechtenstein, deutsches Online-/Offline-Handbuch und deutsche Manpage, mehrsprachige Website, lokalisierte Zahlenformate sowie Feinschliff für schmale Fenster.",
      },
      "v0.9.1": {
        summary:
          "UI-Feinschliff & kleine Korrekturen: flackerfreie Seitenübergänge, sofortige Lauf-Kopfzeile und Ladezustände, passendere Darstellung der Befehls-Karten bei schmalen Fenstern sowie aufgeräumte Website-Übersetzungsstruktur.",
      },
      "v0.9.2": {
        summary:
          "UI-Feinschliff, Barrierefreiheit & Systemabschnitt: Wartungsfilter im Verlauf und automatisches Mitlaufen aktiver Protokolle, klarere Anzeige bei getrennten Laufwerken und nicht erreichbarem Hintergrunddienst, Ein-/Ausblenden per Linksklick im Systemabschnitt, Aktualisieren mit Ctrl+R / F5 sowie verbesserte Fortschritts-Ansagen für Screenreader.",
      },
      "v0.10.0": {
        summary:
          "USB-Automatisierung, Ausschlüsse & Zuverlässigkeit: automatische USB-Einsteck-Backups mit Auswurfschutz und „Sicher entfernen“, Prüfung des Wiederherstellungs-Kits mit optionalen Erinnerungen, Ausschluss-Prüfung, -Übernahme und -Bereinigung, laufende Fehlerzahl, sofortige Wartung sowie automatisches Beenden von Kindprozessen samt Versuch der Sperrfreigabe bei unerwartetem Beenden.",
      },
      "v0.10.1": {
        summary:
          "Sicherheitskorrektur für D-Bus-Abhängigkeit: aktualisiert Kestics D-Bus-Bibliothek (zbus) auf 6.9.0, um RUSTSEC-2026-0724 zu beheben und die lokale D-Bus-Verarbeitung zwischen Desktop-App und Hintergrunddienst abzusichern.",
      },
      "v0.10.2": {
        summary:
          "Wartungs- und Zuverlässigkeitsverbesserungen: saubereres Beenden des Hintergrunddienstes, nicht blockierende Verbindungsprüfungen beim Entfernen eines Ziels, verschlankte interne Module sowie erweiterte automatisierte Tests für Backup-, Wiederherstellungs- und Desktop-Abläufe.",
      },
      "v0.10.3": {
        summary:
          "Klare Rückfragen & ehrlicher Status: Gesamtstatus und Systemabschnitt melden nun Zielprobleme als Warnung, „Gespeichertes Passwort aktualisieren…“ liegt unter Sicherheit neben „Repo-Passwort ändern…“ (und in „Repo-Passwort ändern“) sowie in „Verbindung bearbeiten…“, wenn ein bestehendes Repository verbunden wird, das Aufheben veralteter Sperren fragt nach Bestätigung, und geänderte Aufbewahrungsregeln fragen bei fehlgeschlagener Vorschau vor dem Speichern nach.",
      },
    },
    milestones: [
      {
        id: "v0.10.3",
        name: "Klare Rückfragen & ehrlicher Status",
        scope:
          "Zielprobleme im Gesamtstatus und im Systemabschnitt als Warnung gemeldet, „Gespeichertes Passwort aktualisieren…“ in Sicherheit, in „Repo-Passwort ändern“ und (beim Verbinden eines bestehenden Repositories) in „Verbindung bearbeiten…“ verfügbar, Bestätigung vor dem Aufheben veralteter Sperren, Rückfrage vor dem Speichern von Aufbewahrungsregeln bei fehlgeschlagener Vorschau sowie Verbesserungen bei abweichender USB-Kennung und Hintergrunddienst-Zuverlässigkeit.",
        state: "erledigt",
      },
      {
        id: "v0.10.2",
        name: "Wartungs- und Zuverlässigkeitsverbesserungen",
        scope:
          "Saubereres Beenden des Hintergrunddienstes, nicht blockierende Verbindungsprüfungen beim Entfernen eines Ziels, verschlankte interne Module sowie erweiterte automatisierte Tests für Backup-, Wiederherstellungs- und Desktop-Abläufe.",
        state: "erledigt",
      },
      {
        id: "v0.10.1",
        name: "Sicherheitskorrektur für D-Bus-Abhängigkeit",
        scope:
          "Aktualisiert Kestics direkte zbus-Abhängigkeit auf 6.9.0, um RUSTSEC-2026-0724 (GHSA-pw6x-mf6v-82h4) zu beheben und die lokale D-Bus-Verarbeitung zwischen Desktop-App und Hintergrunddienst abzusichern.",
        state: "erledigt",
      },
      {
        id: "v0.10.0",
        name: "USB-Automatisierung, Ausschlüsse & Zuverlässigkeit",
        scope:
          "Automatische USB-Einsteck-Backups mit Mindestabstand, ruhiger Anzeige bei getrenntem Laufwerk, Auswurfschutz, Abschluss-Hinweis und „Sicher entfernen“, Prüfung des Wiederherstellungs-Kits mit optionaler Erinnerung, Regelprüfung mit Schnellkorrekturen, Ordnerübernahme aus Expertenregeln und Bereinigung fehlender Ausschlüsse, laufende Fehlerzahl, „Wartung jetzt ausführen…“ sowie automatisches Beenden von Kindprozessen samt Versuch der Sperrfreigabe bei unerwartetem Beenden des Hintergrunddienstes.",
        state: "erledigt",
      },
      {
        id: "v0.9.2",
        name: "UI-Feinschliff, Barrierefreiheit & Systemabschnitt",
        scope:
          "Filter „Wartung“ im Verlauf und automatisches Mitlaufen aktiver Laufprotokolle, Beibehalten des letzten Stands mit Zeitstempel bei nicht erreichbarem Hintergrunddienst, Hinweis auf nicht eingesteckte Wechseldatenträger unter Snapshots, Ein-/Ausblenden per Linksklick im Systemabschnitt, Aktualisieren mit Ctrl+R / F5 sowie Screenreader-Ansagen für Fortschrittsbalken.",
        state: "erledigt",
      },
      {
        id: "v0.9.1",
        name: "UI-Feinschliff & kleine Korrekturen",
        scope:
          "Flackerfreie Seitenübergänge, sofortige Lauf-Kopfzeile und Ladezustände, schmale Befehls-Karten ohne Abschneiden, bereinigte Website-Übersetzungsstruktur sowie pfadbezogene CI-Prüfungen.",
        state: "erledigt",
      },
      {
        id: "v0.9.0",
        name: "Sprachen & deutsches Handbuch",
        scope:
          "Vollständige deutsche Oberfläche mit automatischen Varianten für die Schweiz und Liechtenstein, Ein-Datei-Übersetzungsablauf, deutsches Online-/Offline-Handbuch und deutsche Manpage, mehrsprachige Website, lokalisierte Zahlenformate sowie Feinschliff für schmale Fenster.",
        state: "erledigt",
      },
      {
        id: "v0.8.0",
        name: "Einhängen, Ausschlüsse & NAS",
        scope:
          "Schreibgeschütztes FUSE-Einhängen und Dolphin-Integration, optionale Aufbewahrung nicht zugeordneter Snapshots und geführte Bereinigung fremder Snapshots, standardmäßige Beschränkung auf dasselbe Dateisystem mit Einhängepunkt-Vorschau sowie erneute SFTP-/Netzwerkprüfung.",
        state: "erledigt",
      },
      {
        id: "v0.7.1",
        name: "Snapshots & Feinschliff",
        scope:
          "Tab „Snapshots“, Vorschau letzter Snapshots und direkter Link zum letzten Lauf in den Backup-Details, Mehrfachauswahl für Ausschlussordner, zeitplanbewusste Aufbewahrungs-Zeitleiste, ordnererhaltendes Wiederherstellen und dreispaltiges Handbuch-Layout.",
        state: "erledigt",
      },
      {
        id: "M7",
        name: "Updates, Hilfe und Pflege",
        scope:
          "Signiertes APT-Repository und KDE-Discover-Updates, eingebautes Offline-/Online-Handbuch (F1), stündliche Zeitpläne, Snapshot-Löschung, Passwortwechsel, Wiederherstellungs-Kit auf Wechseldatenträgern, bereinigter Diagnose-Export.",
        state: "erledigt",
      },
      {
        id: "M6",
        name: "Einstieg und Sicherheit",
        scope:
          "Einstieg in fünf Schritten, Wiederherstellungs-Kit, Umzug auf neuen Rechner, Aufbewahrungs-Zeitleiste, Barrierefreiheit.",
        state: "erledigt",
      },
      {
        id: "M5",
        name: "Ziele und restic",
        scope: "SFTP, S3, REST, rclone und geprüftes, von Kestic verwaltetes restic.",
        state: "erledigt",
      },
      {
        id: "M4",
        name: "Wiederherstellen",
        scope: "Snapshots durchsuchen, nach Dateien suchen und vergleichen; sichere Überschreibungs-Vorschau.",
        state: "erledigt",
      },
      {
        id: "M3",
        name: "Automatisierung",
        scope:
          "Zeitpläne, Laufbedingungen, Wiederholungen, Überfälligkeits-Prüfungen, Wartung, Ruhezustand.",
        state: "erledigt",
      },
      {
        id: "M2",
        name: "Backup-Konfiguration",
        scope: "Ausschluss-Regeln, Aufbewahrung mit Vorschau, Trockenlauf, Quellenprüfungen.",
        state: "erledigt",
      },
      {
        id: "M1",
        name: "Walking Skeleton",
        scope: "Erstes Backup Ende-zu-Ende als installierbares .deb-Paket.",
        state: "erledigt",
      },
      {
        id: "M0",
        name: "Spike",
        scope: "CXX-Qt, Paketierung, Secret Service, Übersetzungen, Systemabschnitt.",
        state: "erledigt",
      },
    ],
  },
  footer: {
    licensePrefix: "Kestic · GPL-3.0-or-later",
    handbook: "Handbuch",
    sourceOnGithub: "Quelltext auf GitHub",
    builtFromPrefix: "Gebaut aus",
    screenshotsNote: "(Screenshots aus GUI-Tests).",
    disclaimer:
      "Unabhängiges Projekt, nicht verbunden mit KDE e.V. oder {restic}. Schriften: Schibsted Grotesk & IBM Plex Mono (OFL 1.1).",
  },
  screenshots: {
    hero: {
      caption: "Übersicht: gesichert, wartet auf Netzstrom oder überfällig.",
      alt: "Kestic-Übersicht mit Hinweisbanner zum Wiederherstellungs-Kit und drei Backup-Karten: Fotos überfällig wegen nicht verfügbarer Quelle, Laptop wartet auf Netzstrom und Home gerade eben gesichert.",
    },
    setup: {
      caption: "Zusammenfassung: Standardwerte und geschätzte Größe vor dem ersten Backup.",
      alt: "Schritt 5 von 5 Zusammenfassung in Erstes Backup anlegen mit Backup-Name, Quellordner, Ziel, Standardzeitplan und Aufbewahrung, nur dieses Dateisystem, geschätzter Backup-Größe sowie den ausgeschlossenen Ordnern Downloads, Papierkorb und Zwischenspeicher mit Schaltfläche Ändern.",
    },
    automate: {
      caption:
        "Aufbewahrungs-Zeitleiste: sehen, welche Regel jeden Snapshot erhält, mit Details beim Überfahren.",
      alt: "Aufbewahrungseinstellungen mit der Vorlage „Standard“ von 7 täglichen, 4 wöchentlichen und 12 monatlichen Snapshots, einer farblich codierten dreispurigen Zeitleiste mit Einblendung der erhaltenden Regeln beim Überfahren und der Schaltfläche Vorschau.",
    },
    restore: {
      caption: "Die Wiederherstellungs-Vorschau warnt vor dem Überschreiben vorhandener Dateien.",
      alt: "Dialog Wiederherstellen mit „Wohin: An ursprünglichen Ort“ und Auswahl „Vorhandene Dateien: Immer“, Warnung, dass vorhandene Dateien überschrieben werden, und Liste der betroffenen Datei vor dem Bestätigen.",
    },
    destinations: {
      caption:
        "Ziel hinzufügen: lokale Laufwerke, Ordner, SFTP, REST, S3 und rclone-Backends.",
      alt: "Schritt 1 von 4 Ziel-Typ in Ziel hinzufügen mit den Einträgen Externes Laufwerk / USB, Ordner / anderer Datenträger, NAS / Server per SSH, REST-Server, Cloud-Speicher und Cloud-Dienste über rclone.",
    },
    command: {
      caption: "Befehl anzeigen: den genauen restic-Befehl prüfen oder kopieren.",
      alt: "Dialog Befehl · Aufbewahrungsvorschau mit dem restic-forget-Trockenlauf über RESTIC_PASSWORD_COMMAND ohne Geheimnisse sowie den Schaltflächen Kopieren und Schließen.",
    },
  },
};
