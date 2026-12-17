# Entscheide

Übergreifende Architektur- und Projektentscheide sowie Index aller Architecture Decision Records ([adr/](adr/)). Story-Detailentscheide und fachliche Festlegungen stehen direkt an den Akzeptanzkriterien unter [verhalten/index.md](verhalten/index.md), in [restic-integration.md](restic-integration.md) und in [dbus-api.md](dbus-api.md); abgeschlossene Meilenstein-Protokolle aus M0–M6 liegen in der Git-Historie.

| Entscheid | Kernaussage | Details |
| --- | --- | --- |
| Leitprinzip (2026-12-02) | Kestic macht restic für Alltags-Nutzer einfach. Es versteckt nichts – jeder Wert für die Fehlerbehebung oder den Shell-Weg ist erreichbar. Profis erhalten einen dokumentierten Shell-Weg statt exotischer GUI-Optionen, und Wege aus einem Fehler liegen immer in Kestic, nie «restic von Hand ausführen». | [../../AGENTS.md](../../AGENTS.md) §Ziel, [ui/index.md](ui/index.md) K2 |
| Zielgruppe und Scope | Desktop-App für Endnutzer mit geführten Standardwerten und Expertenmodus für volle restic-Syntax; läuft in der Benutzer-Session ohne Root-/Systembackups und ohne Linger | FR-02, [architecture.md](architecture.md) |
| Domänenmodell und Snapshots | Backups als Paare Quelle → Ziel; Ziel als eigene Einheit; Snapshot-Gruppierung über Backup-Tag (`kestic:<id>`), unabhängig vom Hostnamen | [domain-model.md](domain-model.md), [ADR 0006](adr/0006-snapshot-gruppierung-ueber-backup-tag.md) |
| Tech-Stack | Rust + CXX-Qt + Kirigami (QML) | [architecture.md](architecture.md), [ADR 0001](adr/0001-tech-stack-rust-cxx-qt-kirigami.md) |
| Hintergrunddienst und Tray | XDG-Autostart ohne systemd-Timer; Tray-Eintrag bleibt registriert, solange der Hintergrunddienst läuft | [architecture.md](architecture.md), [ADR 0003](adr/0003-daemon-mit-xdg-autostart.md), [ADR 0009](adr/0009-tray-sichtbarkeit.md) |
| Config und Secrets | TOML ohne Secrets; Passwörter und Zugangsdaten ausschliesslich über Secret Service / KWallet (via `RESTIC_PASSWORD_COMMAND` bzw. Kindprozess-Umgebung) | [domain-model.md](domain-model.md), [ADR 0004](adr/0004-secret-service-als-einziger-speicher.md), [ADR 0005](adr/0005-config-toml.md) |
| restic-Bereitstellung | Mindestversion 0.18.0; System-restic bevorzugt, sonst PGP- und SHA-256-geprüfter Download (root-geschütztes `gpgv`) | [restic-integration.md](restic-integration.md), [ADR 0008](adr/0008-restic-mindestversion-und-bereitstellung.md) |
| Wiederherstellungs-Kit und Schlüssel | Eigener widerrufbarer restic-Key; Schlüssel-Schreibpfade halten die fünf Sicherheitsregeln ein | [architecture.md](architecture.md) §Schlüsselbehandlung, [ADR 0007](adr/0007-wiederherstellungs-kit-eigener-key.md) |
| Packaging und APT-Repository | Nativ `.deb` auf TUXEDO OS (Qt ≥ 6.10, KF ≥ 6.24), Flatpak Phase 2; signiertes APT-Repository `/apt/` mit DEP-11 für KDE Discover, Updates nur über `apt`/Discover | [architecture.md](architecture.md) §Packaging, [ADR 0002](adr/0002-nativ-zuerst-flatpak-phase-2.md) |
| Release-Prozess | Versionen nur aus Git-Tags (`Cargo.toml` fest `0.0.0`); normale Releases (`vX.Y.Z`) als «Latest», Branch-Builds (`-next.<k>` auf `next-release`) und `-rc.<k>` als Pre-Releases; Highlights in `docs/releases/<tag>.md`, kein `CHANGELOG.md` | [architecture.md](architecture.md) §Release, [../releases/README.md](../releases/README.md) |
| Website und Handbuch | Projektseite in `site/` (Astro, TypeScript, pnpm); `site/src/content/docs/` (`en` + `de`) speist Online-Handbuch (`/kestic/docs/`, `/kestic/de/docs/`, automatisch abgeleitetes `/kestic/de-ch/docs/`) sowie Offline-HTML (`/usr/share/doc/kestic/html/` + `de/` im `.deb`); Screenshots aus GUI-Smokes | [architecture.md](architecture.md) §Showcase-Seite |
| Code-Struktur | Gliederung nach Fachbereichen mit Sichtbarkeit als Grenze; stabil nach aussen ist nur die D-Bus-API; Grössengrenzen 150 Zeilen pro Funktion und 1500 Zeilen pro Quelldatei | [architecture.md](architecture.md) §Code-Struktur, [ADR 0011](adr/0011-code-nach-fachbereichen.md) |
| Qualität und Tests | Warnungsfreie Builds (Rust, C++, QML, REUSE) ohne Unterdrückungen; `cargo deny`; dual-version restic-Tests nur bei versionsabhängigem Verhalten; prüfbare UI-Aussagen tragen einen AC oder «nach MVP» | [test-strategy.md](test-strategy.md), [../../AGENTS.md](../../AGENTS.md) |
| Renovate: Automerge | Patch-, Digest-, Lockfile- und Minor-Updates ab `1.x` automatisch nach grünen Pflicht-Checks; Majors, `0.x`-Minors sowie `restic`, `rest-server` und `rclone` prüft ein Mensch; `typescript < 7`; CXX-Qt-Crates und `cxx-kde-frameworks` als eine Gruppe | [architecture.md](architecture.md), `.github/renovate.json` |
| Name und Lizenz | Kestic (`GPL-3.0-or-later`, REUSE 3.0) | Abschnitt [Name und Lizenz](#name-und-lizenz), [ADR 0010](adr/0010-lizenz-und-reuse.md) |
| Übersetzungskataloge (i18n) | `po/de/kestic.po` in Standarddeutsch (Eszett, `„…“`, `%1 %`); `de_CH` und `de_LI` beim Build per `msgfilter` erzeugt (`ss`, `«…»`, `%1%`); `po/kestic.pot` als Vorlage und jede weitere Sprache als Ein-Datei-PR `po/<lang>/kestic.po` (100 % übersetzt, 0 fuzzy); `docs/spec/` bleibt in Schweizer Rechtschreibung ohne Eszett | NFR-06, [ui/index.md](ui/index.md) U11, [ui/stil-und-texte.md](ui/stil-und-texte.md) §12.1, #216 |

## Name und Lizenz

**Name:** Kestic (`GenericName=Backup Tool` gemäss Desktop-Entry-Spezifikation).

**Lizenz:** `GPL-3.0-or-later` für Rust-/QML-Quellcode, REUSE 3.0 mit `reuse lint` in `just verify`; Details pro Dateityp in [ADR 0010](adr/0010-lizenz-und-reuse.md).
