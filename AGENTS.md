# AGENTS.md – Kestic

Einstieg für alle Agenten (Claude Code, Antigravity u. a.). Zuerst lesen, dann nur die Spec-Teile laden, die die aktuelle Story braucht.

## Ziel

Kestic ist eine native KDE-Plasma-Desktop-App, die restic-Backups für Endnutzer einfach macht und gleichzeitig die volle restic-Konfiguration erlaubt («So einfach wie Déjà Dup, so mächtig wie restic»). Stack: Rust + CXX-Qt + Kirigami (QML). Lizenz: `GPL-3.0-or-later`, REUSE 3.0.

**Leitprinzip:** Kestic macht restic für Alltags-Nutzer einfach. Es versteckt nichts – jeder Wert für die Fehlerbehebung oder den Shell-Weg ist erreichbar. Profis erhalten einen dokumentierten Shell-Weg statt exotischer GUI-Optionen, und Wege aus einem Fehler liegen immer in Kestic, nie «restic von Hand ausführen».

## Spec – was wann laden

| Datei | Inhalt | Laden, wenn … |
| --- | --- | --- |
| [docs/spec/verhalten/index.md](docs/spec/verhalten/index.md) | Übersicht der Funktionsbereiche, Definition of Done, AC-Format | immer (kurz) |
| `docs/spec/verhalten/<bereich>.md` | Akzeptanzkriterien (Verhaltensvertrag) nach Funktionsbereich (Meilensteine und Stories liegen auf GitHub) | der Funktionsbereich der Story |
| [docs/spec/glossary.md](docs/spec/glossary.md) | verbindliche Begriffe UI ↔ Code ↔ restic | immer (Begriffe nie selbst erfinden) |
| [docs/spec/requirements.md](docs/spec/requirements.md) | FR/NFR mit IDs, Prioritäten, Festlegungen | die IDs, die die Story nennt |
| [docs/spec/decisions.md](docs/spec/decisions.md), [docs/spec/adr/](docs/spec/adr/) | Entscheide und Begründungen | wenn eine Story einen Entscheid berührt |
| [docs/spec/domain-model.md](docs/spec/domain-model.md) | Ziel, Backup, Lauf, Zustände, Config, Persistenz | `core`-Stories |
| [docs/spec/architecture.md](docs/spec/architecture.md) | Komponenten, Daemon, Packaging, Secrets, Zeitsteuerung, Tech-Stack, Code-Struktur, Bedrohungsmodell | `daemon`-, Packaging-, System-Stories, Modulablage |
| [docs/spec/restic-integration.md](docs/spec/restic-integration.md) | restic-Befehle, Flags, JSON, Exit-Codes → Meldungen, Mindestversion | alles, was restic aufruft |
| [docs/spec/dbus-api.md](docs/spec/dbus-api.md) | Daemon ↔ GUI | D-Bus-, GUI-Stories |
| [docs/spec/ui/index.md](docs/spec/ui/index.md) + [docs/spec/ui/verfassung.md](docs/spec/ui/verfassung.md) + ein Teil aus `docs/spec/ui/` | GUI-Spec (Index, Verfassung `V-01`–`V-08` + Teil laut «Teile»-Tabelle) | GUI-Stories |
| [docs/spec/test-strategy.md](docs/spec/test-strategy.md) | Testebenen, AC-Struktur, Testqualität, Fixtures, Isolation | jede Story mit Tests |
| [docs/spec/manual-acceptance.md](docs/spec/manual-acceptance.md) | Prüfungen, die ein Mensch macht | Meilenstein-Abschluss |

Sprache der Spec: Deutsch (Schweizer Rechtschreibung, ohne Eszett). Code, Bezeichner und `msgid` auf Englisch; `po/de/kestic.po` nutzt Standarddeutsch mit `ß` und `„…“` (U11), `de_CH` und `de_LI` werden beim Build mit `msgfilter` erzeugt (`ss`, `«…»`, `%1%`).

## Skills – wann welchen laden

Projektspezifische Skills liegen agenten-neutral unter [.agents/skills/](.agents/skills/) (via Symlink auch unter `.gemini/skills/` und `.claude/skills/` eingebunden). Vor der Arbeit an passenden Stories die zugehörige `SKILL.md` lesen:

| Skill | Datei | Laden, wenn … |
| --- | --- | --- |
| CXX-Qt & Kirigami | [kestic-cxxqt-kirigami](.agents/skills/kestic-cxxqt-kirigami/SKILL.md) | `gui/`, QML, `QAbstractListModel`, Offscreen-Smoke, Barrierefreiheit (NFR-09) |
| D-Bus, Daemon & Fakes | [kestic-dbus-and-fakes](.agents/skills/kestic-dbus-and-fakes/SKILL.md) | `daemon/`, `zbus`, Tray, Notifications, Secret Service, System-Fakes (UPower/NM/logind/UDisks2) |
| restic-Integration | [kestic-restic-integration](.agents/skills/kestic-restic-integration/SKILL.md) | `restic`-Aufrufe, JSON-Parsing, Exit-Codes, SFTP/S3/REST-Tests, Download/PGP, Keys |
| i18n | [kestic-i18n](.agents/skills/kestic-i18n/SKILL.md) | neue/geänderte UI-Strings (`po/de/kestic.po`), `kestic-i18n`, sprachunabhängige Codes, Text-Lints |
| Meilenstein-Autonomie | [kestic-milestone-autonomy](.agents/skills/kestic-milestone-autonomy/SKILL.md) | ein Meilenstein weitgehend selbstständig auf dem Integrationsbranch `next-release` läuft (Story-Alltag in `SKILL.md`, Vertrag in `story-contract.md`, Kickoff/Sync/DoD in `milestone-lifecycle.md`) |
| Leitstand | [leitstand](.agents/skills/leitstand/SKILL.md) | eine Session die Agenten eines Meilensteins überwacht und als Maintainer auf `next-release` handelt (Instanz-Vorlage [.devcontainer/leitstand.env.example](.devcontainer/leitstand.env.example), Projektwissen unter `LEITSTAND_KNOWLEDGE`) |

## Arbeitsweise

1. **Story wählen:** Issue aus dem aktuellen GitHub-Meilenstein wählen (Reihenfolge/Abhängigkeiten im Issue, Verhaltensvertrag in `docs/spec/verhalten/`).
2. **Recherche & Inner-Loop:** Bei mehreren Spec-/Code-Abhängigkeiten zuerst mit Read-Only-Research-Subagenten eine kompakte AC-/UI-/Glossar-Checkliste extrahieren. Unabhängige Teilaufgaben (`core` / `daemon` / `gui`, separate Testdateien) im **gemeinsamen Checkout** parallelisieren (nie zwei Schreibzugriffe gleichzeitig auf dieselbe Datei). Im Inner-Loop gezielt testen (`cargo test -p …`, `clippy`, betroffene Smoke-Szenen); auf Hintergrund-Tasks/Subagenten reaktiv warten statt pollen.
3. **Tests zuerst:** ACs lesen (neue/geänderte ACs im selben PR in `docs/spec/verhalten/` eintragen). Jedes AC (ausser «Test: manuell») hat einen automatisierten Test; Rust-Tests entstehen zuerst und schlagen fehl. Testnamen/-kommentare nennen die AC-ID; jede Teil-Aussage `(a)`, `(b)`, … hat eine eigene Assertion ohne `||`-Rückfallebene und ohne `let _ =` auf Messwerte ([docs/spec/test-strategy.md](docs/spec/test-strategy.md)).
4. **Umsetzung:** Gemäss [docs/spec/architecture.md](docs/spec/architecture.md) §Code-Struktur (`core/src/<modul>.rs` bzw. `core/src/<bereich>/<modul>.rs`, Unit-Tests in `<modul>/tests.rs`, `daemon/src/service/…`, `gui/src/<bereich>/…` mit eigener QML-Datei statt `Main.qml`); GUI dünn, Logik in `core`.
5. **GUI-Abschluss:** Offscreen-Screenshots unter `target/smoke-artifacts/` visuell prüfen; neue UI-Strings in `po/de/kestic.po` nachführen.
6. **Verifikation:** `just verify` muss grün sein. Manuelle ACs nicht selbst abhaken, sondern in [docs/spec/manual-acceptance.md](docs/spec/manual-acceptance.md) offen lassen.
7. **Meilenstein-Abschluss:** Englisches [README.md](README.md) mit dem Meilenstein-Stand abgleichen (`docs/spec/` bleibt einsprachig Deutsch). Der Abschluss-PR nach `main` legt `docs/releases/<tag>.md` an ([docs/releases/README.md](docs/releases/README.md)). Keine Versionsnummern in `Cargo.toml` ändern; Versionen kommen nur aus Git-Tags, und Tags/Releases legt nur der Release-Workflow an (gestartet vom Maintainer; Agenten können ihn nicht starten).

## Prüfbefehl

`just verify` (`scripts/verify-parallel.sh`) umfasst `cargo fmt --check`, `cargo clippy -D warnings` (inkl. `kestic-gui` mit `test-harness`), `cargo nextest` (inkl. Prüfung, dass `.deb` keinen Test-Harness enthält), `cargo deny check`, restic-Integrationstests (aktuelle Version + 0.18.0 bei versionsabhängigem Verhalten, [docs/spec/test-strategy.md](docs/spec/test-strategy.md)), QML-Smoke + Offscreen-Screenshots, `reuse lint` und Grössenprüfung.

## Harte Regeln

### Test-Isolation

Tests berühren nie echte Benutzerdaten oder -konfiguration:

- `HOME`, `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`, `XDG_RUNTIME_DIR` zeigen auf ein Tempdir.
- Eigener `dbus-run-session`; nie die D-Bus-Session des Benutzers, nie die echte KWallet.
- Nur Temp-Repos und lokale Testserver auf Zufallsport (`rest-server`, `rclone serve s3`, Benutzer-`sshd`); nie echte Repos.
- SSH nur mit `-o UserKnownHostsFile=<Tempdir-Pfad>`, `-F <Test-ssh_config>`, `-o IdentitiesOnly=yes` (OpenSSH löst `~` über `/etc/passwd` auf, nicht über `$HOME`).
- Nichts unter `/etc/xdg/autostart` voraussetzen oder schreiben; keine echten Autostart- oder systemd-Einträge anlegen.
- Tests laufen nicht als root.

### Testqualität

- Eine Testfunktion pro AC oder pro Story (keine Sammeltests über mehrere Stories); jede Teil-Aussage `(a)`, `(b)`, ... eines ACs erhält eine eigene Assertion.
- Keine Assertion mit `||` als Rückfallebene, kein `let _ =` auf Messwerte; jeder Test muss fehlschlagen, wenn man das Feature entfernt ([docs/spec/test-strategy.md](docs/spec/test-strategy.md)).

### Zeitquelle (P36)

Keine direkte Systemuhr-Abfrage (`SystemTime::now()`, `OffsetDateTime::now_utc()` o. ä.) in `core` oder `daemon`; jede zeitabhängige Logik nutzt den `Clock`-Trait aus `core/src/clock.rs`.

### Warnungen & Lints (NFR-12)

Jede Warnung in Rust (`clippy -D warnings`), C++ (`build.rs`), QML (`stderr` im Offscreen-Smoke), gettext/PO oder `reuse lint`, die sich sauber beheben lässt, muss an der Ursache behoben werden (Refactoring/Parameter-Structs, toten Code entfernen, Drittanbieter-/Systemheader via `-isystem` einbinden). Keine Warnungsunterdrückungen (`#[allow(...)]`, `#![allow(...)]`, `#pragma`, `#[ignore]` o. ä.) als Abkürzung — Ausnahmen nur lokal für unveränderliche externe Protokollsignaturen (z. B. `org.freedesktop.Notifications.Notify`) oder Cargo-Test-Hilfsmodule (`tests/common/mod.rs`), nie modul-/crateweit im Produktionscode.

Zusätzlich gelten ohne Ausnahmen die Grössengrenzen aus [docs/spec/architecture.md](docs/spec/architecture.md) §Code-Struktur: `too_many_lines` (Schwelle 150 Zeilen in `clippy.toml`) und maximal 1500 Zeilen pro `.rs`-, `.qml`- und `.cpp`-Datei unter `src/` (ohne Tests und generierten Code), geprüft durch `just verify`.

### Stack- & Werkzeug-Leitplanken (aus M0)

- **Workspace-Grenzen:** Datei-Lesetools (`view_file`) nur im Repo aufrufen; bei Bedarf für System-QML (`/usr/lib/...`) oder `~/.cargo/...` über die Shell (`run_command`) nachschauen oder den passenden Skill laden.
- **Umgebung:** Falls `cargo`/`just` in einer Non-Interactive-Shell fehlen, `~/.cargo/bin` in `PATH` einbinden; `rust-version` in `Cargo.toml` entspricht der Toolchain in `rust-toolchain.toml` (Renovate hebt beide gemeinsam an) und gilt auch für `clippy`.
- **Abhängigkeits-Updates:** Sie kommen als PRs von Renovate (`.github/renovate.json`, Übersicht im Issue «Dependency Dashboard»); ob eine Kombination passt, entscheidet `just verify`. Patch-, Digest-, Lockfile- und Minor-Updates ab 1.x mergt Renovate nach grünen Pflicht-Checks selbst; Majors, `0.x`-Minors sowie restic, rest-server und rclone nie (typescript bleibt unter 7). restic 0.18.0 bleibt als Mindestversion in `scripts/bootstrap.sh`.
- **i18n-Tests:** `glibc` ignoriert `LANGUAGE` bei `LANG=C.UTF-8` → Tests mit `LANG=en_US.UTF-8` und `LANGUAGE=de|en` ausführen.

### Stop & Ask

Bei diesen Punkten **nicht** selbst entscheiden:

- Spec ändern (inkl. Akzeptanzkriterien),
- neue Abhängigkeit (Crate, Systempaket, Werkzeug),
- zweite Pipeline, zweiter Parser/Renderer oder zweiter Generator für eine bereits gelöste Aufgabe (siehe «Single Pipeline»),
- lizenzrelevante Crates,
- destruktive Operationen gegen Repos, die keine Temp-Repos sind.

Mechanik: In einem Meilenstein-Lauf über GitHub-Issues ([kestic-milestone-autonomy](.agents/skills/kestic-milestone-autonomy/SKILL.md)) die Frage als Kommentar im Issue der Story festhalten (Optionen und Empfehlung nennen), das Label `needs-maintainer` setzen und mit der nächsten unabhängigen Story weitermachen; im interaktiven Betrieb direkt nachfragen.

### Single Pipeline (1 Werkzeug pro Aufgabe)

Dieselbe Aufgabe (z. B. Markdown → HTML, Link-/Anker-Auflösung, Validierung, Quoting oder Artefakt-Generierung) wird **nie** in zwei Sprachen oder zwei Pipelines parallel nachgebaut. Das führende Werkzeug besitzt die Pipeline (z. B. `site/` mit Astro & TypeScript für Online- und Offline-Handbuch, ohne `.js`-Dateien unter `site/src/` und ohne zweiten Markdown-Renderer in Rust). Bevor eine zweite Pipeline oder ein zweiter Parser/Renderer eingeführt würde: **Stop & Ask**.

### Stimme & Textkultur (öffentliche Texte)

Öffentliche Texte ([README.md](README.md), `site/`, `docs/releases/`, UI-Texte und Fehlermeldungen):

- **Positiv und ruhig:** beschreiben, was Kestic *tut* und *unterstützt* — keine defensiven Negativlisten («was nicht geht», soweit nicht echte Einschränkung/Sicherheit).
- **Keine Vergleiche mit Drittprojekten:** andere Backup-Tools oder Desktop-Apps nie als Abgrenzung oder Benchmark nennen.
- **Alltagssprache ohne Kunstwörter:** verständliche Begriffe statt interner Kürzel oder Kunstwörter (z. B. kein `MVP`, `secret-free`, `zero-knowledge`).
- **Ehrliche Datenschutz-Hinweise:** klar unterscheiden zwischen Geheimnissen (Passwörter/Tokens bleiben im Passwortspeicher) und sichtbaren Metadaten wie Pfaden oder Hostnamen (z. B. in Logs oder Diagnose-Exporten).

### Secrets

Secrets nie in argv, Logs, Config oder Testausgaben. Repo-Passwort nur über `RESTIC_PASSWORD_COMMAND` → `kestic secret get <ziel-id>`; Backend-Credentials nur per Umgebung im Kindprozess (NFR-02).

### Begriffe

Nur Begriffe aus [docs/spec/glossary.md](docs/spec/glossary.md). Nicht verwenden: «Profil», «Job», «Ignore», «Advanced-Modus».

### Kommentare

Kommentare erklären, was Code tut, und höchstens warum. Keine Verweise auf Entscheide, Varianten («Option A+»), Daten, Abnahmen oder Review-Runden; die Herkunft gehört in Commit-Message, PR und Spec. Spec-IDs (Story, AC, FR/NFR, P-Nummern) im Produktionscode nur, wo sie die einzige Erklärung wären; dann stattdessen das Warum ausschreiben. In Tests bleiben AC-IDs Pflicht.

### Lizenz

Jede neue Datei mit SPDX-Header gemäss Lizenzregel in [docs/spec/decisions.md](docs/spec/decisions.md); `reuse lint` muss grün sein.
