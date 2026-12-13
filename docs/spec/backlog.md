# Backlog und Verhaltens-Spezifikation

Alle aktiven Akzeptanzkriterien (AC) seit dem MVP (`v0.6.0`, 38 MVP-Anforderungen aus [requirements.md](requirements.md), laufend ergänzt ab `v0.7.0`) liegen nach Fachbereich gegliedert unter `docs/spec/verhalten/`. Meilensteine und Stories werden ab M7 direkt auf GitHub (Milestones und Issues) geplant; neue `docs/spec/milestones/m<n>-….md`-Dateien entstehen nicht mehr.

## Verhalten nach Fachbereich

| Fachbereich | Inhalt | ACs | Datei |
| --- | --- | --- | --- |
| Backup & Verlauf | Domänenmodell, Config TOML, Quellen, Ausschluss-Regeln, Aufbewahrung, Backup-Lauf, Verlauf, Logs, Befehlstransparenz, Shell-Umgebung | 137 | [verhalten/backup.md](verhalten/backup.md) |
| Wiederherstellen | Snapshot-Liste, Vergleichen, Durchsuchen, Suche, Wiederherstellen, Pfad-Abbildung, Einhängepunkt-Warnung, fremde Snapshots | 91 | [verhalten/wiederherstellen.md](verhalten/wiederherstellen.md) |
| Ziele & restic | Ziel-Typen (Lokal, USB, REST, SFTP, S3, generisch), Host-Schlüssel, Verfügbarkeit, Repo-ID-Abgleich, restic-Runner und -Bereitstellung, Fehlerabbildung | 110 | [verhalten/ziele.md](verhalten/ziele.md) |
| Onboarding & Schlüssel | Onboarding, Passwortprüfung, Secrets, Wiederherstellungs-Kit, Schlüssel-Schreibpfad, Metadaten-Snapshot, Backups übernehmen, Neuer Rechner, Bedrohungsmodell | 98 | [verhalten/schluessel.md](verhalten/schluessel.md) |
| Zeitsteuerung & Daemon | D-Bus-API, Autostart, Zeitplan, Überfälligkeit, Laufbedingungen, Backoff, Warteschlange, Wartung, Locks, Pause, Monitoring, Ruhezustand, Nachholen, Paket-Update, Plasma-Fortschritt | 98 | [verhalten/zeitsteuerung.md](verhalten/zeitsteuerung.md) |
| Oberfläche & Barrierefreiheit | Hauptfenster, Übersicht, Seitenaktionen, Darstellung, Texte, Tray, Benachrichtigungen, i18n, Tastenkürzel, Systemeinstellungen, Screenreader, Fokus | 87 | [verhalten/oberflaeche.md](verhalten/oberflaeche.md) |
| Plattform & Qualität | Spike-Grundlagen (M0), `.deb`-Paket, AppStream, CLI, Hilfe im MVP, Release-Artefakte, CI, Spec-Prüfungen, Daemon-Ende (`SIGTERM`), Revision/Konflikte, Hygiene, Code-Struktur | 154 | [verhalten/plattform-und-qualitaet.md](verhalten/plattform-und-qualitaet.md) |
| **Total** | | **775** | |

## Meilensteine (Historie MVP und Planung auf GitHub)

Das MVP entstand in sieben abgeschlossenen und auf TUXEDO OS manuell abgenommenen Meilensteinen (M0 Spike → M1 Walking Skeleton → M2 Backup-Konfiguration → M3 Automatisierung, parallel M4 Restore `v0.4.0` und M5 Ziele/restic `v0.5.0`/`v0.5.1` → M6 Onboarding und Sicherheit als MVP `v0.6.0`). Ihre ehemaligen Meilenstein-Dateien sind in der Git-Historie archiviert; ihre Akzeptanzkriterien leben oben nach Fachbereich weiter.

Nach dem MVP: [milestones/nach-mvp.md](milestones/nach-mvp.md) (sortiert in «GUI», «Shell-Weg», «Gestrichen» sowie «Infrastruktur & Qualität»). Konkrete Meilensteine ab M7 werden auf GitHub geplant und verwalten ihre Stories als Issues; neue oder geänderte ACs landen beim Abschluss einer Story im passenden Fachbereich unter `docs/spec/verhalten/`.

Versionen und Releases: ein Release pro Meilenstein (`v0.4.0`, `v0.5.0`, `v0.6.0`, `v0.7.0`, danach thematische Releases ab `v0.7.1`; `v1.0.0` legt der Maintainer später fest), dazwischen ein Pre-Release pro Merge in den Integrationsbranch `next-release` (früher `m<n>`); Releases ohne Zusatz sind normale Releases («Latest»), nur `-next.<k>` (historisch `-m<n>.<k>`) und `-rc.<k>` sind Pre-Releases; Ablauf in [architecture.md](architecture.md) §Release (Q7).

## Definition of Done

- **Story:** alle ACs der Story als automatisierte Tests grün in `just verify` (Test-Ebenen und Isolation: [test-strategy.md](test-strategy.md)), in der passenden Datei unter `docs/spec/verhalten/` nachgeführt; ACs mit «Test: manuell» in [manual-acceptance.md](manual-acceptance.md) abgehakt.
- **Meilenstein:** alle Stories des GitHub-Meilensteins erledigt, manuelle Abnahme des Meilensteins in [manual-acceptance.md](manual-acceptance.md) vollständig; der Abschluss-PR nach `main` bringt die Highlights `docs/releases/<tag>.md` ([architecture.md](architecture.md) §Release).

## Format der Akzeptanzkriterien

`AC-M<n>-<story>-<nr>` (Referenzen in Klammern) – *Gegeben* … *wenn* … *dann* … · Test: Unit | Integration | D-Bus | GUI-Smoke | manuell.
