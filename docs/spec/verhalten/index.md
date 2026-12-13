# Verhaltens-Spezifikation

Alle aktiven Akzeptanzkriterien (AC) seit dem MVP (`v0.6.0`, 38 MVP-Anforderungen aus [requirements.md](../requirements.md), laufend ergänzt ab `v0.7.0`) liegen nach Fachbereich gegliedert in diesem Verzeichnis. Meilensteine und Stories werden ab M7 direkt auf GitHub (Milestones und Issues) geplant; neue `docs/spec/milestones/m<n>-….md`-Dateien entstehen nicht mehr.

## Fachbereiche

| Fachbereich | Inhalt | Datei |
| --- | --- | --- |
| Backup & Verlauf | Domänenmodell, Config TOML, Quellen, Ausschluss-Regeln, Aufbewahrung, Backup-Lauf, Verlauf, Logs, Befehlstransparenz, Shell-Umgebung | [backup.md](backup.md) |
| Wiederherstellen | Snapshot-Liste, Vergleichen, Durchsuchen, Suche, Wiederherstellen, Pfad-Abbildung, Einhängepunkt-Warnung, fremde Snapshots | [wiederherstellen.md](wiederherstellen.md) |
| Ziele & restic | Ziel-Typen (Lokal, USB, REST, SFTP, S3, generisch), Host-Schlüssel, Verfügbarkeit, Repo-ID-Abgleich, restic-Runner und -Bereitstellung, Fehlerabbildung | [ziele.md](ziele.md) |
| Onboarding & Schlüssel | Onboarding, Passwortprüfung, Secrets, Wiederherstellungs-Kit, Schlüssel-Schreibpfad, Metadaten-Snapshot, Backups übernehmen, Neuer Rechner, Bedrohungsmodell | [schluessel.md](schluessel.md) |
| Zeitsteuerung & Daemon | D-Bus-API, Autostart, Zeitplan, Überfälligkeit, Laufbedingungen, Backoff, Warteschlange, Wartung, Locks, Pause, Monitoring, Ruhezustand, Nachholen, Paket-Update, Plasma-Fortschritt | [zeitsteuerung.md](zeitsteuerung.md) |
| Oberfläche & Barrierefreiheit | Hauptfenster, Übersicht, Seitenaktionen, Darstellung, Texte, Tray, Benachrichtigungen, i18n, Tastenkürzel, Systemeinstellungen, Screenreader, Fokus | [oberflaeche.md](oberflaeche.md) |
| Plattform & Qualität | Spike-Grundlagen (M0), `.deb`-Paket, APT-Repository, AppStream, CLI, Hilfe, Release-Artefakte, CI, Spec-Prüfungen, Daemon-Ende (`SIGTERM`), Revision/Konflikte, Hygiene, Code-Struktur | [plattform-und-qualitaet.md](plattform-und-qualitaet.md) |

## Meilensteine und Releases

Das MVP entstand in sieben abgeschlossenen und auf TUXEDO OS manuell abgenommenen Meilensteinen (M0 Spike → M1 Walking Skeleton → M2 Backup-Konfiguration → M3 Automatisierung, parallel M4 Restore `v0.4.0` und M5 Ziele/restic `v0.5.0`/`v0.5.1` → M6 Onboarding und Sicherheit als MVP `v0.6.0`). Themen nach dem MVP stehen unter [milestones/nach-mvp.md](../milestones/nach-mvp.md); neue oder geänderte ACs landen beim Abschluss einer Story im passenden Fachbereich oben.

Versionen und Releases (`v0.4.0` bis `v0.7.0`, thematische Releases ab `v0.7.1`, Pre-Releases auf `next-release`) sind in [architecture.md](../architecture.md#release) beschrieben.

## Definition of Done und AC-Format

- **Story:** Alle ACs der Story sind als automatisierte Tests in `just verify` grün ([test-strategy.md](../test-strategy.md)) und im passenden Fachbereich nachgeführt; ACs mit «Test: manuell» bleiben bis zur Abnahme in [manual-acceptance.md](../manual-acceptance.md) offen.
- **Meilenstein:** Alle Stories des GitHub-Meilensteins sind abgeschlossen, die manuelle Abnahme in [manual-acceptance.md](../manual-acceptance.md) ist vollständig und der Abschluss-PR nach `main` bringt die Highlights `docs/releases/<tag>.md`.
- **AC-Format:** `AC-M<n>-<story>-<nr>` (Referenzen in Klammern) – *Gegeben* … *wenn* … *dann* … · Test: Unit | Integration | D-Bus | GUI-Smoke | manuell.
