# Architektur

Domänenmodell und Persistenz: [domain-model.md](domain-model.md). D-Bus-Schnittstelle: [dbus-api.md](dbus-api.md). restic-Fakten: [restic-integration.md](restic-integration.md). Entscheide: [decisions.md](decisions.md).

## Komponenten und Ausführung

```
┌──────────────────┐  D-Bus   ┌──────────────────────────────┐  spawn + JSON  ┌────────┐
│ gui              │◄────────►│ daemon (XDG-Autostart)       │───────────────►│ restic │
│ CXX-Qt + Kirigami│          │ Scheduler, Warteschlangen,   │                └────────┘
└────────┬─────────┘          │ Tray (ksni), Notifications,  │
         │                    │ UPower-/NM-/logind-Signale   │
         │                    └──────────────┬───────────────┘
         │      ┌──────────────────────┐     │
         └─────►│ core (reines Rust)   │◄────┘   Modell, Config (TOML/serde), restic-Runner,
                │                      │         JSON-Parser, Secrets, Scheduler,
                └──────────────────────┘         Quellen-/Bedingungs-Checks
                           ▲
         `kestic secret get <ziel-id>`  ◄── RESTIC_PASSWORD_COMMAND / Expertenmodus
```

- **Binaries:** ein Binary `kestic` mit Unterbefehlen `kestic` (GUI), `kestic daemon`, `kestic secret get`; `.desktop` für die GUI, Autostart-Eintrag für den Daemon (F19). Im MVP lädt damit auch der Daemon Qt (E17, FR-52).
- **Daemon = einziger Executor und Zustands-Owner.** Startet mit der Session über `/etc/xdg/autostart/<app-id>.daemon.desktop` aus dem Paket (wie Déjà Dup; ein Eintrag in `~/.config/autostart` bliebe nach `apt remove` verwaist) mit `Exec=kestic daemon --autostart` und `TryExec=/usr/bin/kestic` (E11, P34). Der Daemon startet damit für jeden Benutzer: **mit `--autostart` und ohne Kestic-Konfiguration beendet er sich sofort** (kein Tray, NFR-11 bleibt gewahrt). Von der GUI gestartet (ohne `--autostart`) bleibt er und nimmt die erste Konfiguration entgegen (Onboarding, F14). Pro Benutzer abschaltbar in den Systemeinstellungen unter «Autostart» (XDG-Override mit `Hidden=true` **[angenommen, Plasma-KCM-Toggle noch nicht separat manuell geprüft]**). App-ID im Reverse-DNS-Format einer eigenen Domain: `net.daester.Kestic` (`org.kde.*` nur für offizielle KDE-Projekte).
- **Nach `apt remove`:** Dateien unter `/etc` sind Conffiles und bleiben bis `purge` **[verifiziert: M0-S05, M1-S17 (dpkg-Standard)]** → Autostart-Eintrag nach `remove` vorhanden, aber dank `TryExec` inaktiv; nach `purge` entfernt (P34).
- **Paket-Update:** dpkg ersetzt das Binary per `rename`, das alte Inode bleibt offen → der Daemon prüft `/proc/self/exe` auf «(deleted)» sowie den Inode-Vergleich `(st_dev, st_ino)` ohne zusätzliche `inotify`-Abhängigkeit **[verifiziert: M0-S10]**; der automatische Neustart nach dem laufenden Lauf nutzt diese Erkennung ab der Paket-Update-Integration (E11).
- **Daemon ↔ GUI (F14):** Nur der Daemon schreibt Config und Zustand; die GUI ändert über D-Bus-Aufrufe (`core` validiert). Bus-Name als Single-Instance-Lock (Autostart + GUI starten keinen zweiten Daemon). Interface versioniert (`net.daester.Kestic1`), eigenes Artefakt [dbus-api.md](dbus-api.md). Die GUI meldet dem Daemon `WindowActive(bool, page)` (U17), damit er Hinweise im Fenster statt doppelt anzeigen kann; Systembenachrichtigungen bleiben gemäss F3.
- **Ende per `SIGTERM` (M6-S36):** Beim Logout beendet systemd den Daemon (`app-…@autostart.service`) mit `SIGTERM`. Der Daemon fängt das Signal über `signal-hook` ab (ohne eigenen `unsafe`-Handler; `SIGINT` und `SIGHUP` bleiben unverändert): Ab dem Signal startet kein restic mehr (weder Warteschlange noch Zeitplan noch D-Bus-Aufruf), jeder laufende restic-Prozess erhält `SIGTERM` und gibt seine Sperre frei. Der Daemon wartet höchstens 10 s ab dem Signal, gemeinsam für alle Prozesse; danach erhalten die verbliebenen samt Nachkommen `SIGKILL` (ihre Sperre bleibt liegen wie nach einem Absturz). Er schreibt jeden laufenden oder wartenden Lauf als `unterbrochen` in die Historie, ohne den Termin als erledigt zu werten, gibt Busnamen und Einzelinstanz-Sperre frei und startet kein ersetztes Binary neu. `ConfirmQuit` bleibt wie bisher.
- **[verifiziert: Referenzsystem]** Plasma nutzt `systemd-xdg-autostart-generator`: XDG-Autostart-Einträge laufen als `app-…@autostart.service`.
- **Eigener Scheduler im Daemon:** berechnet fällige Läufe aus Zeitplan + letztem erfolgreichem Lauf. **Nachholen:** beim Daemon-Start und nach dem Aufwachen aus dem Suspend (logind-Signal `PrepareForSleep`) werden überfällige Läufe gestartet, sofern die Laufbedingungen erfüllt sind. Fehlt der Snapshot des letzten Erfolgs im Ziel (AC-M6-42-1), ist das Backup fällig und der Scheduler rechnet ab dem neusten noch vorhandenen Snapshot statt ab dem letzten Lauf. Die Uhr ist injizierbar (Clock-Trait in `core` ab M1, damit M5 nicht von M3 abhängt; P36, AC-M1-18-1).
- **GUI startet den Daemon bei Bedarf** (z. B. nach Absturz oder deaktiviertem Autostart) und zeigt an, wenn er nicht läuft. Ohne laufenden Daemon gibt es keine geplanten Läufe → Monitoring-Warnung (FR-12).
- **Tray = sichtbares Gesicht des Daemons** (gleicher Prozess, `ksni`): Status, Fortschritt (Prozent, verarbeitete Bytes, geschätzte Restzeit aus den `backup --json`-Status-Meldungen, P5), nächster Lauf, «Jetzt sichern», «Pausieren», «Laufendes Backup abbrechen» (FR-21), «Kestic öffnen», «Dateien wiederherstellen…» (ab M4, AC-M4-05-24), «Kit erzeugen…» (ab M6, AC-M6-10-1), «restic aktualisieren…» (nach MVP, FR-51), «Kestic beenden…» (NFR-11). **SNI-Status (K1 = B):** Tray-Eintrag immer registriert, solange der Daemon läuft; Status und Overlay je Gesamtstatus gemäss Tabelle in [ui/tray-und-benachrichtigungen.md](ui/tray-und-benachrichtigungen.md) §10.1: `NeedsAttention` bei blockierendem Zustand, Fehler, überfällig; `Active` bei Warnung, Lauf, Pause; sonst `Passive` (auch wartet, unterbrochen, nie gelaufen); Plasma zeigt `Passive` im ausgeklappten Bereich **[verifiziert: Referenzsystem Plasma 6.6.6 (M0-S11, M1-S11)]**.
- **Benachrichtigungen:** Der Daemon sendet über `org.freedesktop.Notifications` (`notify-rust`); Plasma zeigt sie im Benachrichtigungsbereich und in dessen Verlauf. Weil der Daemon weiterläuft, kann er auf Aktionen reagieren («Details» öffnet die GUI beim Lauf, «Erneut versuchen»).
- **Vorteil:** gleicher Mechanismus nativ und im Flatpak (Background-Portal), ohne systemd-Timer, Laufbedingungen und Signale an einem Ort.

## Packaging

| | Nativ (`.deb`, MVP) | Flatpak (Phase 2) |
| --- | --- | --- |
| restic | System-restic ≥ 0.18.0 oder App-verwaltet (FR-33) | gebündelt |
| Autostart Daemon | XDG-Autostart (`/etc/xdg/autostart/`, E11) | Background-Portal (`RequestBackground` mit `autostart`); KDE-Portal implementiert `Background` **[verifiziert: Referenzsystem]** |
| Dateizugriff | voll (Benutzer) | `--filesystem=home` bzw. `host` |
| Secrets | Secret Service (KWallet) via Rust-Crate | siehe dieses Dokument |
| `restic mount` (FUSE) | möglich | problematisch → Browsing via `ls --json` |
| Root-/Systembackup | ausser Scope | ausser Scope |

- Entwicklung nativ einfacher (keine Sandbox), Verteilung per Flatpak einfacher (ein Paket für alle Distros); Befehlsdarstellung (FR-34) packaging-abhängig.
- **`gpgv` ist eine `Depends` des `.deb`** (in `gui/Cargo.toml`, `[package.metadata.deb]`). Kestic prüft damit die Signatur des App-verwalteten restic (FR-33, «restic-Bereitstellung») und sucht zur Laufzeit keinen Ersatz. `ssh` und `rclone` sind keine Abhängigkeit; fehlen sie, zeigt der Ziel-Typ «braucht Installation». Das `.deb` nennt sie unter `Suggests: rclone, openssh-client` (Debian Policy 7.2: machen Kestic nützlicher, die meisten Installationen brauchen sie nicht), nie unter `Depends` oder `Recommends`.
- **Build des `.deb` nur über `just deb`:** Es setzt `--remap-path-prefix` (Rust) und `-ffile-prefix-map` (C++), damit `/usr/bin/kestic` keine Pfade des Build-Rechners enthält (NFR-01); ein direktes `cargo deb` tut das nicht. Ebenso baut `just deb` das Offline-Handbuch aus `site/` über Astro (`site/astro.offline.config.ts`) in `/usr/share/doc/kestic/html/` mit ein (einzige Handbuch-Pipeline, siehe [§Showcase-Seite](#showcase-seite-github-pages)). Die Dev-Fallbacks für Icons und Übersetzungen aus dem Quellbaum gibt es nur in Debug- und `test-harness`-Builds.
- **Build-Stand im Journal:** Die Startzeile des Daemons nennt Version (aus den Git-Tags, §Release) und Git-Stand des Builds (`kestic-daemon 0.4.0 (a561018[-dirty]): started (pid …)`), ermittelt von `daemon/build.rs` über `kestic-build-stamp` und `git`; der Stand ist ohne `git` oder ausserhalb eines Checkouts `unknown`. Nach einem Paket-Update (M3-S11) unterscheidet sich vorher und nachher nur dieser Stand (AC-M3-11-4).
- **Signiertes APT-Repository (`#276`):** Das `.deb` installiert den öffentlichen Ed25519-Paket-Signierschlüssel `/usr/share/keyrings/kestic-archive-keyring.gpg` (erzeugt aus `packaging/apt/kestic-archive-keyring.asc`) und richtet über `debconf` (`Depends: debconf (>= 0.5) | debconf-2.0`; `config`, `templates`, `postinst`, `postrm`) auf Wunsch `/etc/apt/sources.list.d/kestic.sources` im deb822-Format für `https://swissbite.github.io/kestic/apt` (`stable`/`main`/`amd64`) ein (Opt-out sowie manuell angepasste oder gelöschte Dateien nach Debian Policy 10.7.3 werden respektiert; `postrm purge` entfernt nur eine Kestic-verwaltete Datei). Updates kommen allein über `apt` bzw. KDE Discover; Kestic fragt im Hintergrund nicht nach eigenen App-Updates.

## Native Pakete

**[verifiziert: Referenzsystem]** Referenzsystem TUXEDO OS 24.04.5 (Ubuntu-Basis noble): Plasma 6.6.6, KDE Frameworks 6.24.0, Kirigami 6.24.0 (`qml6-module-org-kde-kirigami`), Qt 6.10.2. Das restic aus den Ubuntu-24.04-Paketquellen ist 0.16.4 (zu alt, FR-33).

- Ein auf dem Referenzsystem TUXEDO OS gebautes `.deb` braucht Qt ≥ 6.10 und KF ≥ 6.24.
  - Bibliotheken: Abhängigkeiten berechnet `dpkg-shlibdeps`; `libqt6core6t64` und `libqt6qml6 (>= 6.10)` stehen zusätzlich von Hand in `Depends`. QML wird nur als Bytecode kompiliert (`qmlcachegen --only-bytecode`), weil das C++ der AOT-Kompilierung private Qt-Symbole nutzt und das `.deb` an die exakte Qt-Patchversion bindet.
  - QML-Module (Kirigami, QtQuick) werden erst zur Laufzeit geladen → **manuell** als `Depends` mit Mindestversion, z. B. `qml6-module-org-kde-kirigami (>= 6.24)`, `qml6-module-org-kde-kirigamiaddons-datetime (>= 1.11)`, `qml6-module-org-kde-kirigamiaddons-tableview (>= 1.11)` (laut [ui/index.md](ui/index.md), freigegeben; Version 1.11.0 nur auf dem Referenzsystem TUXEDO OS verifiziert, für Ubuntu 26.04 und KDE neon nicht geprüft).
- `Recommends: restic (>= 0.18.0)`. **[verifiziert: Referenzsystem, Test-Paket mit `apt-get -s install`]** apt listet restic unter «Empfohlene Pakete», installiert es nicht und installiert das Paket trotzdem.
- **Passende Systeme** (laut packages.ubuntu.com / packages.debian.org / Release-News):

| System | Plasma / KF / Qt | passt |
| --- | --- | --- |
| TUXEDO OS 24.04 | 6.6.6 / 6.24 / 6.10.2 | ✅ Referenz |
| Ubuntu/Kubuntu 26.04 | 6.6.4 / 6.24 / 6.10.2 | ✅ |
| KDE neon (Ubuntu-24.04-Basis) | 6.8.1 / 6.31 / Qt-6-Minor nicht geprüft | ✅ voraussichtlich |
| Debian 13 | 6.3.6 / 6.13 / 6.8.2 | ❌ |
| Kubuntu 24.04 | 5.27.11 (Plasma 5) | ❌ |

- Mindest-Basis = TUXEDO. Breitere Basis nur durch Bauen auf dem ältesten Zielsystem (Container).
- Andere Paketformate (rpm, AUR) nicht im MVP.

## Release

Entscheide vom 2026-11-22 ([decisions.md](decisions.md), Q7) sowie Umstellung auf thematische Meilensteine nach `v0.7.0`. Ein Release pro Meilenstein oder Wurf (`v0.4.0` nach M4, `v0.5.0` nach M5, `v0.6.0` nach M6, `v0.7.0` nach M7; `v1.0.0` legt der Maintainer später fest, Entscheid 2026-11-26). Dazwischen erscheint mit jedem Merge in den neutralen Integrationsbranch `next-release` (früher `m<n>`) ein Pre-Release.

- **Release-Art (Entscheid 2026-11-26, #224):** Ein Tag `v<major>.<minor>.<patch>` ohne Zusatz (`v0.6.0`, später `v1.x`) ist ein normales GitHub-Release und trägt die Markierung «Latest». Nur Branch-Builds (`v<major>.<minor>.<patch>-next.<k>` auf `next-release` bzw. historisch `v0.<n>.0-m<n>.<k>`) und `-rc.<k>` (Release-Kandidaten) sind Pre-Releases und nie «Latest». Der Workflow setzt `prerelease` aus dem Tag-Zusatz und `make_latest` nur bei normalen Releases; der Trockenlauf zeigt die geplanten Flags (AC-M6-16-1 bis -16-4).

- **Version nur aus Git-Tags:** Kein Commit ändert eine Versionsnummer. `Cargo.toml` trägt fest `0.0.0`, alle Crates haben `publish = false`. Das Crate `kestic-build-stamp` (`build-stamp/`) bestimmt die Version beim Build: `KESTIC_VERSION`, wenn gesetzt (der Release-Workflow setzt sie aus dem Tag), sonst `git describe --tags --match 'v*'` in Debian-Form (`v0.4.0` → `0.4.0`, `v0.4.0-m4.3` → `0.4.0~m4.3`, zwei Commits danach `0.4.0~m4.3+2.g<hash>`), sonst `0.0.0~dev+g<hash>` bzw. ausserhalb eines Checkouts `0.0.0~dev`. `~` sortiert ein Pre-Release vor sein Release, so ersetzt `0.4.0` in apt jedes `0.4.0~m4.<k>`. Der Daemon (`build.rs`) legt sie als `KESTIC_VERSION` in das Binary; Startzeile im Journal, Tray-Zeile und «Über Kestic» zeigen sie. `just deb` holt sie über das Binary von `kestic-build-stamp` und übergibt sie mit Revision `-1` an `cargo deb --deb-version`.
- **Release:** startet nur der Maintainer, in GitHub unter Actions → «Release» → «Run workflow» auf `main`, mit der Wahl `major`, `minor`, `patch`, `premajor`, `preminor`, `prepatch` oder `prerelease` (Bedeutung wie `semver inc` von npm; die `pre…`-Stufen geben Release-Kandidaten `-rc.<n>`). Die nächste Version folgt auf den höchsten `v*`-Tag auf `main`, Pre-Releases der Integrationsbranches eingeschlossen: nach `v0.4.0-m4.12` gibt `minor` `v0.4.0`. Dafür kommt der Integrationsbranch `next-release` (früher `m<n>`) mit einem Merge-Commit nach `main` (kein Squash, kein Rebase), sonst liegen seine Tags nicht auf `main`; der Trockenlauf zeigt die berechnete Version vorher. Ein Release braucht die Highlights `docs/releases/<tag>.md` (Format in [../releases/README.md](../releases/README.md)), die der Meilenstein-Agent im Abschluss-PR anlegt; ein Release-Kandidat nimmt die Highlights seiner Version, falls vorhanden. Der Workflow wartet auf den grünen Verify-Lauf des Commits auf `main` (erscheint er nicht innerhalb von 5 Minuten, bricht er ab; sonst höchstens 90 Minuten), baut das `.deb` im CI-Image über `just deb` (dieselben Schritte wie der Job `release` in `verify.yml`), legt erst dann den Tag über die API an (ohne Commit) und veröffentlicht das Release. Agenten können ihn nicht starten: Die GitHub-App der Agenten hat nur `actions: read`.
- **Pre-Release pro Merge:** Jeder Push auf `next-release` baut das `.deb` und veröffentlicht `v<nächster-Patch>-next.<k>` (Debian-Version `<nächster-Patch>~next.<k>`), `k` = Anzahl First-Parent-Commits seit dem jüngsten Release-Tag auf `main`; ältere `m<n>`-Branches veröffentlichen weiterhin `v0.<n>.0-m<n>.<k>` seit `m<n>-start`. Die Notes nennen die geschlossenen Issues, auf die der gemergte PR verweist (`#<n>` in Titel oder Text; Schlüsselwörter wie «Closes» verknüpfen bei PRs in andere Branches als `main` nichts), und die generierten PRs seit dem vorherigen Pre-Release des Branches. Ohne Highlights, ohne Screenshots und ohne Warten auf Verify (der PR war vor dem Merge grün). Pro Branch bleiben die neuesten drei Pre-Releases, ältere werden samt Tag gelöscht.
- **Release-Notes:** bis auf die Highlights ohne Handarbeit: Highlights, die geschlossenen Issues des bzw. der in den Highlights genannten thematischen GitHub-Meilensteine mit Links, die von GitHub generierte Liste aller PRs seit dem letzten Release ohne Pre-Release-Suffix (bei Pre-Releases eines Branches seit dessen vorherigem Pre-Release), nach Labels gruppiert (`.github/release.yml`). Ein `CHANGELOG.md` gibt es nicht; die Releases sind der Changelog.
- **Assets:** `.deb`, `SHA256SUMS` (mit dem Dateinamen, wie GitHub das Asset führt: GitHub ersetzt `~` durch `.`, AC-M6-15-1) und eine Build-Provenance-Attestation des `.deb` (`actions/attest-build-provenance`), bei einem Release zusätzlich die Screenshots der GUI-Smoke-Tests aus dem Verify-Lauf (`kestic_<version>_screenshots.zip`) und die Screenshots der AppStream-Metainfo einzeln unter ihren festen Namen aus `packaging/screenshots.tsv` (AC-M6-23-4); die Metainfo im `.deb` verweist auf diese Assets ihres eigenen Releases. Voll-Releases (`kind == 'release'`, `latest == 'true'`, nicht bei `dry-run` oder Pre-Releases) hängen über das geschützte Environment `apt-release` und `scripts/build-apt-repo.py build` zusätzlich das signierte APT-Repository `apt-repo.tar.gz` (`pool/`, `Packages*`, DEP-11 `Components-amd64.yml.gz` samt 64×64- und 128×128-PNG-Icons für KDE Discover, `Release`/`InRelease`/`Release.gpg` und `kestic-archive-keyring.gpg`) als Release-Asset an. Das Release entsteht als Entwurf mit allen Dateien und wird dann veröffentlicht; ein erneuter Lauf übernimmt seinen eigenen Tag und ersetzt seinen Entwurf, ein veröffentlichtes Release fasst er nicht an.
- **Trockenlauf:** Die Option `dry-run` (Voreinstellung) durchläuft alles ausser Tag, Attestation und Release, auch auf anderen Branches als `main`, und zeigt Version, Release-Notes und Dateien in der Job-Zusammenfassung. Ohne Verify-Lauf des Commits nimmt er die Screenshots des letzten grünen Laufs auf `main` oder läuft ohne Screenshots weiter.
- **Tag-Schutz:** Ein Ruleset auf `refs/tags/v*` erlaubt Anlegen, Ändern und Löschen nur der Admin-Rolle und der GitHub App «Kestic Release» (nur `contents: write`, nur auf diesem Repo installiert). Der Workflow legt Tags an und löscht alte Pre-Release-Tags mit einem kurzlebigen Token dieser App (`actions/create-github-app-token`; Client-ID in der Actions-Variable `RELEASE_APP_CLIENT_ID`, Schlüssel im Actions-Secret `RELEASE_APP_PRIVATE_KEY`). Die Integration «GitHub Actions» selbst kann in einem Repo eines persönlichen Kontos keine Ausnahme eines Rulesets sein. Die App der Agents hat keine Ausnahme.
- **Rechte:** pro Job minimal; `contents: write` nur im Job `publish` (Tag, Release, generierte Notes, Aufräumen), `id-token: write` und `attestations: write` nur im Job `attest`. Ausser dem Schlüssel der Release-App und den Signier-Secrets im geschützten Environment `apt-release` (`APT_GPG_PRIVATE_KEY`, `APT_GPG_PASSPHRASE`) braucht der Workflow keine weiteren Secrets; Concurrency pro Branch, alle Releases in einer Gruppe.

## Showcase-Seite (GitHub Pages)

Entscheid vom 2026-11-20 ([decisions.md](decisions.md)). Die englische Projektseite liegt in `site/` (Astro, TypeScript, pnpm) und erscheint unter `https://swissbite.github.io/kestic/`.

- **Werkzeuge:** Versionen exakt in `site/package.json` und `site/pnpm-lock.yaml`; pnpm über `packageManager`, Node über `devEngines.runtime` (pnpm lädt die gepinnte Version selbst). `site/pnpm-workspace.yaml` verlangt ein Mindestalter neuer Paketversionen (`minimumReleaseAge`) und lässt den optionalen Bilddienst `sharp` weg. `astro check` läuft vor jedem Build.
- **Offline-Handbuch (`#562`, `#389`):** `site/src/content/docs/` (Englisch und Deutsch unter `de/`) ist die einzige Markdown-Quelle: Astro erzeugt daraus sowohl das Online-Handbuch (`/kestic/docs/`, `/kestic/de/docs/`, sowie automatisch aus `de` abgeleitetes `/kestic/de-ch/docs/`) als auch das eigenständige Offline-HTML (`site/astro.offline.config.ts`, eingebettetes CSS und klassisches Skript aus TypeScript ohne `<script type="module">` oder root-relative Pfade), das im `.deb` für `en` und `de` unter `/usr/share/doc/kestic/html/` bzw. `/usr/share/doc/kestic/html/de/` liegt; zudem liegt die übersetzte Handbuchseite unter `/usr/share/man/de/man1/kestic.1.gz`.
- **Screenshots:** `site/src/screenshots.ts` listet die gezeigten Bilder mit Grösse, Bildunterschrift und Alt-Text. Die Integration `site/src/integrations/screenshots.ts` kopiert genau diese Dateien aus `target/smoke-artifacts/` bzw. `KESTIC_SCREENSHOTS_DIR` nach `site/public/screenshots/`; fehlt ein Bild oder stimmt seine Grösse nicht, bricht der Build ab. Ausnahme sind Builds von PRs (`KESTIC_SCREENSHOTS_ALLOW_MISSING=true`): Sie nehmen die Screenshots von `main`, in denen neu gelistete Bilder noch fehlen, und melden das nur als Warnung. Die Bilder werden nie committet.
- **Pipeline:** `.github/workflows/pages.yml` startet nach jedem erfolgreichen Verify-Lauf eines Pushs auf `main` (`workflow_run`, nur Pushs dieses Repos), lädt dessen Artefakt `smoke-artifacts`, baut die Seite aus dem aktuellen `main` (nie aus einem Ref aus den Event-Daten; ist `main` inzwischen weiter, folgt mit dessen Verify-Lauf ein weiterer Deploy) und veröffentlicht sie mit `actions/deploy-pages`; kein `gh-pages`-Branch. PRs, die `site/` ändern, bauen nur. Die Seite zeigt den Commit der Screenshots als «Development preview». Ist das Artefakt des neuesten Verify-Laufs auf `main` abgelaufen (Aufbewahrung 5 Tage), nimmt die Pipeline das Screenshot-Paket des neuesten Releases und zeigt dessen Version und Commit (AC-M6-14-5). Pull Requests, die nur Dokumentation oder die Seite ändern, überspringen die aufwendigen Teile von `verify`; die Pflichtprüfung `verify` meldet trotzdem (AC-M6-14-1 bis -14-4). Der Build sucht das neueste endgültige Release (höchster Tag `vX.Y.Z` ohne Zusatz, also ohne die Pre-Releases `-next.<k>`, `-m<n>.<k>` und `-rc.<k>`, unabhängig davon, welches Release GitHub als «Latest» führt; AC-M6-16-3) und zeigt dessen Version mit Download des `.deb`; ohne Release bleibt «no release yet» mit der Anleitung zum Selberbauen. Nach dem Veröffentlichen eines Releases startet der Release-Workflow die Pipeline auf `main` neu (`workflow_dispatch`). Später ([§Release](#release)) sollen auch die Screenshots aus dem Release kommen. Nach `pnpm build` lädt `pages.yml` zudem `apt-repo.tar.gz` aus dem neuesten Voll-Release, prüft Signaturen und Prüfsummen via `scripts/build-apt-repo.py unpack` (`--verify-key` und `--sha256sums`) und entpackt das signierte APT-Repository atomar unter `/apt/` (`https://swissbite.github.io/kestic/apt`).
- **Lokal:** `just site` (setzt einen Smoke-Lauf voraus), `just site-dev`, `just site-preview`. Für das Offline-Handbuch im `.deb` (`just deb`) und die Handbuch-Tests (`pnpm test`) nutzt auch `just verify` die in `site/` gepinnte pnpm-/Node-Toolchain.

## Agent-Container (Entwicklung)

Für weitgehend selbständige Arbeit eines Coding-Agenten (unter `.devcontainer/agents/`: `claude` für Claude Code als Standard und `antigravity` für Antigravity CLI `agy`) gibt es unter `.devcontainer/` einen rootless Podman-Container auf Basis des CI-Images: Dev-Container-Beschreibung (`devcontainer.json`, `Containerfile`) und das Startskript `.devcontainer/kestic-agent.sh`, das ohne devcontainer-CLI auskommt. Das Repo wird im Container geklont, nie aus dem Host eingebunden; Zugang zu GitHub nur über kurzlebige Installation-Tokens der GitHub App `kestic-agent` in `/run/kestic-agent-token/gh-token` (`tmpfs`, `0400`, ohne Administration und Workflows; der private Schlüssel bleibt auf dem Host); kein Zugriff auf Home-Ordner, Schlüsselbund, D-Bus oder SSH-Agent des Hosts. Ausgehend nur HTTPS zu der gemeinsamen Allowlist (`.devcontainer/allowed-domains.txt`: GitHub, crates.io, rustup, PGP-Keyserver, rclone u. a.) plus der Allowlist des gewählten Backends (`.devcontainer/agents/<backend>/allowed-domains.txt`, z. B. Anthropic bzw. Google/Antigravity) über dnsmasq und nftables. Der Agent läuft als `kesticci` ohne Capabilities, bekommt seinen Auftrag aus einem GitHub-Issue und liefert einen PR; Merges nach `main` lehnt der Container ab (Schutz gegen Versehen, bindend ist das Ruleset auf `main`), die macht ein Mensch. Details, Grenzen und Bedienung: `.devcontainer/README.md`.

## Secrets

- **Secret Service API** (`org.freedesktop.secrets`) über den direkten Client `SecretServiceStore` (`daemon/src/secrets.rs`) auf Basis von `zbus 6.3.0` (statt `secret-service`/`keyring`, vgl. [ADR 0001](adr/0001-tech-stack-rust-cxx-qt-kirigami.md)) → auf Plasma KWallet, auf GNOME GNOME Keyring.
- Pro Ziel: Alltags-Repo-Passwort + Backend-Credentials (REST-Passwort, S3-Access-Key und -Secret-Key, als «Geheim» markierte Umgebungsvariablen des generischen Formulars). Die Recovery-Passphrase (FR-35) wird **nicht** gespeichert.
- SFTP meldet sich nur mit einem SSH-Schlüssel ohne Passphrase oder über den ssh-agent an (`BatchMode=yes`); Kestic speichert keine SSH-Passphrase (nach dem MVP, [milestones/nach-mvp.md](milestones/nach-mvp.md)).
- Übergabe an restic: NFR-02.
- **[verifiziert: Referenzsystem]** KWallet stellt `org.freedesktop.secrets` bereit; mit PAM-Entsperrung (`libpam-kwallet5`) ist die Wallet nach dem Login offen, Autostart-Dienste laufen in der Session und erreichen KWallet. `secret-tool` (`libsecret-tools`) ist keine Voraussetzung.
- Ohne PAM-Entsperrung erkennt `SecretServiceStore` gesperrte Collections (`LockedOrPromptRequired`) und löst über `org.freedesktop.Secret.Prompt` die interaktive Entsperrung (`unlock_interactive()`) aus **[verifiziert: D-Bus-Fake (`daemon/tests/it/m1_s05_secrets.rs`) + Live-Unlock auf TUXEDO OS; isolierte PAM-freie Session bleibt für M6]** → App erkennt und meldet das (AC-M1-13-5).
- Bedrohungsmodell: siehe Abschnitt «Bedrohungsmodell» (F18).

**Flatpak (Phase 2):**

- **[verifiziert: Referenzsystem]** Das Secret-Portal implementiert KWallet (`kwallet.portal` aus Paket `kwallet6`; `kde-portals.conf`: `org.freedesktop.impl.portal.Secret=kwallet`), seit KDE Frameworks 6.2 ([KDE-Bug 466197](https://bugs.kde.org/show_bug.cgi?id=466197)).
- Das Portal liefert jeder App ein eigenes Secret ([Portal-Doku](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Secret.html)); dass libsecret damit eine verschlüsselte Datei im App-Ordner führt bzw. wo libsecret im Flatpak die Secrets ablegt: **[nicht belegt, in Phase 2 prüfen]**.
- Ein restic-Pfad aus der Sandbox (`/app/bin/restic`) gilt auf dem Host nicht; Secrets im App-Ordner findet ein Host-`secret-tool` nicht → FR-34 nutzt den App-Helfer `flatpak run --command=kestic <app-id> secret get …`.

## Zeitsteuerung, Laufbedingungen und Fehlerbehandlung

- **[verifiziert: Referenzsystem]** Plasma 6.6 läuft als systemd-User-Units (`plasma-plasmashell.service`), `Linger=no` → Session-gebundene Dienste laufen genau dann, wenn eine Session besteht.
- KDE hat keine eigene Zeitplanung für Anwendungen; KCron (KCM «Geplante Aufgaben», gepflegt, Qt 6) bearbeitet crontab. Kestic plant selbst im Daemon (dieses Dokument).
- **Autostart-Daemon statt systemd-Timer:** Abwägung (Sichtbarkeit, Beenden, Benachrichtigungen, Fortschritt, Laufbedingungen, Nachholen nach Suspend, übersprungene `Condition…=`-Starts, Flatpak, Ressourcen) in [ADR 0003](adr/0003-daemon-mit-xdg-autostart.md).
- **[verifiziert: Referenzsystem]** NetworkManager liefert per D-Bus `Metered` (global und pro Gerät), Gerätetyp und `Connectivity`; UPower liefert `OnBattery`.
- «Metered» ist bei NetworkManager eine Schätzung, u. a. nach Gerätetyp und DHCP-Option `ANDROID_METERED` ([NM-Doku](https://networkmanager.dev/docs/api/latest/nm-dbus-types.html)); `connection.metered` lässt sich pro Verbindung manuell setzen. Ob ein iPhone-Hotspot erkannt wird: nicht belegt → die robuste Option ist «nur in Netzwerk X».
- **Ziel nicht erreichbar – Erkennung (P32):** Vorab-Check vor jedem Lauf je Backend: Lokal/Laufwerk = Pfad vorhanden (F10); REST/S3/Cloud = TCP-Verbindung + HTTP-Antwort mit Connect-Timeout 10 s; SFTP = `restic cat config` mit `ConnectTimeout=10` in `sftp.args` und Kestic-Timeout 15 s (reine SFTP-Server erlauben keine Shell-Befehle); übrige Backends (B2, Azure, GCS, Swift, rclone) = `restic cat config` mit Kestic-Timeout 15 s. Der restic-Aufruf des Verbindungstests (`TestDestinationConnection`), der Prüfung von `AddDestination` und `UpdateDestination` im Modus `"connect"` (`cat config`, nicht `init`) und der Passwortprüfung von `UpdateDestinationPassword` (dasselbe `cat config`, für jeden Ziel-Typ) endet ebenfalls nach spätestens 15 s bzw. sofort bei einem eindeutigen Fehler, den restic sonst minutenlang wiederholen würde; dann meldet der Test «Server antwortet nicht» (`not_responding`) mit der Handlung «Adresse prüfen und erneut testen». Scheitert er → `ausstehend` (Grund «Ziel nicht erreichbar»), restic wird nicht gestartet. Exit 1 eines laufenden restic wird nach Meldung eingeteilt: nicht erreichbar / DNS / Auth / sonst (Tabelle in `restic-integration.md`). Gestoppter Server → Status spätestens nach 15 s. Gelingt der Vorab-Check und bricht restic danach mit Verbindungsfehler ab, gilt der Lauf als vorübergehender Fehler (F2: `ausstehend` + Backoff). Nach erfolgreichem Vorab-Check kann restic Backend-Fehler intern länger wiederholen **[angenommen]**; Kestic setzt kein Laufzeit-Timeout, der Benutzer kann abbrechen (FR-21).
- **Zeitplan-Anker (AC-M3-01-8):** Ein neuer oder geänderter Zeitplan (Backup, Aufräumen, Prüfen) zählt ab dem Zeitpunkt der Änderung: Termine davor werden nicht nachgeholt, die Überfällig-Zählung eines Backups beginnt neu. Aufräumen und Prüfen haben je einen eigenen Anker; ein unveränderter Zeitplan behält seinen. Fällig ist ein Termin nach dem späteren von letztem Lauf und Anker, ohne beides nach der Registrierung. Persistenz in `history.db`: beim Backup der Anker `backup_state.baseline_at_unix`, beim Ziel `destination_state.prune_schedule_set_at_unix` und `check_schedule_set_at_unix`. Ein gespeicherter Zeitplan, der dem bisherigen gleicht, ändert nichts.
- **Neuversuch nach Fehler (F2):** Vorübergehende Fehler (Netzwerk, Ziel nicht erreichbar, Lock/Exit 11): Backoff 5 / 15 / 60 Min. (gezählt ab Ende des letzten Versuchs), danach nächster regulärer Termin; Alert erst bei «überfällig». Exit 11 beim `backup` selbst → `ausstehend` + Backoff; Exit 11 beim nachfolgenden `forget` → Lauf `Warnung` + «forget offen» (F4). Dauerhafte Fehler (Exit 12 falsches Passwort, Exit 10 Repository fehlt, abgelehnte Backend-Anmeldung, ab M5 auch unbekannter oder geänderter SFTP-Host-Schlüssel, AC-M5-01-4, AC-M5-01-7): sofort Alert, kein Neuversuch, geplante Läufe gesperrt, bis ein Lauf des Backups wieder ohne solchen Fehler endet (z. B. nach «Gespeichertes Passwort aktualisieren…» und «Jetzt sichern»). Übrige Fehler (z. B. Platte voll, unbekannte Exit-Codes): sofort Alert, kein Neuversuch für den fälligen Termin, der nächste reguläre Termin läuft normal. `--retry-lock` wird bewusst **nicht** gesetzt; Kestic wiederholt selbst, damit Status und Backoff sichtbar bleiben **[verifiziert: restic-Default «no retries»]** (P33).
- **Ruhezustand / Deckel zu (F9):** **[verifiziert: Referenzsystem]** `systemd-inhibit`: Modus `delay` gibt es nur für `sleep` und `shutdown`, verzögert höchstens `InhibitDelayMaxSec` (Default 5 s); logind-Default `LidSwitchIgnoreInhibited=yes` → Deckel zu schläft trotz Inhibitor. Kestic setzt während eines Laufs: (1) **Inhibit über das Desktop-Portal** (`org.freedesktop.portal.Inhibit`, Flags Idle + Suspend; KDE-Portal implementiert `Inhibit` **[verifiziert: Referenzsystem]**) gegen automatischen Ruhezustand bei Inaktivität, sichtbar in Plasma; (2) logind-Inhibitor `sleep` im Modus `delay`, um restic bei Deckel zu sauber zu beenden → Lauf `unterbrochen`, nach dem Aufwachen `ausstehend`. Dass PowerDevil das Portal-Inhibit bei Inaktivität respektiert, ist belegt **[verifiziert: M0-S10, AC-M0-10-1; `PortalInhibitGuard` muss die `zbus::Connection` dauerhaft halten]**.

## Onboarding und Ziel-Typen

Ablauf FR-38 (5 Schritte):

1. **Quelle** – Default `$HOME`, ändern über den KDE-Dateidialog (Portal `FileChooser`).
2. **Ziel-Typ** – Liste sortiert nach «bereit» vor «braucht Installation» (Erkennung zur Laufzeit über vorhandene Programme; `rclone` ist typischerweise nicht vorinstalliert):

| Ziel-Typ | restic-Backend | braucht lokal |
| --- | --- | --- |
| Externes Laufwerk / USB | local | – (Erkennung Wechseldatenträger via UDisks2) |
| Ordner / anderer Datenträger | local | – |
| NAS / Server per SSH | sftp | `ssh` |
| REST-Server (z. B. auf dem NAS) | rest | – |
| Cloud-Speicher S3-kompatibel, Backblaze B2, Azure, Google Cloud, Swift | s3, b2, azure, gs, swift | – |
| Cloud-Dienste über rclone (Google Drive, OneDrive, Dropbox …) | rclone | `rclone` |

   - Für «braucht Installation»: Erklärung, Paketname und Befehl `sudo apt install <Paket>` zum Kopieren; danach erneut prüfen. Einen Knopf «In Discover öffnen» (`appstream://`-URL) gibt es nur für Pakete mit AppStream-Komponente; `rclone` und `openssh-client` haben keine **[verifiziert: Referenzsystem, `appstreamcli get`]**, also kein Knopf.
   - Die Erkennung läuft im Daemon, weil er restic startet: Es zählt der `PATH` des Daemons (`ListDestinationTypes`). Pakete: `openssh-client` für `ssh`, `rclone` für `rclone`, beide ohne AppStream-Komponente.
   - «Externes Laufwerk» ist ein lokales Ziel (`local`) auf einem Wechseldatenträger. Kestic speichert nur den Pfad; Bezeichnung und FS-UUID ermittelt es zur Laufzeit (UDisks2, `/proc/self/mountinfo`) und zeigt sie nur an.
   - Nicht als eigener Typ: SSHFS-Mount (SFTP-Backend direkt ist einfacher), SMB/Windows-Freigabe (restic rät von CIFS ab; nur als bereits eingehängter Ordner mit Warnhinweis). Netzwerkorte aus Dolphin (`smb://`, `sftp://`) sind KIO-Adressen, keine Dateipfade; ohne `kio-fuse` für restic nicht nutzbar → Dateidialog auf lokale Pfade beschränken.
3. **Ziel-Details** – Formular je Typ, Verbindungstest, Erkennung «Repo existiert» → verbinden, sonst `init`.
4. **Passwort + Wiederherstellungs-Kit** (FR-35).
5. **Zusammenfassung** – Zeitplan, Ausschlüsse, Aufbewahrung mit Defaults, Grössenschätzung (FR-17) → «Jetzt sichern» oder «Speichern, später sichern».

## SFTP und Host-Schlüssel

- **Bekannte Server:** Kestic führt eine eigene Datei `~/.local/share/kestic/known_hosts` (`$XDG_DATA_HOME/kestic/`). ssh liest sie zusammen mit `~/.ssh/known_hosts` und der Systemdatei `/etc/ssh/ssh_known_hosts`; Kestic schreibt nur die eigene und ändert die anderen nie. Beide Pfade bildet Kestic aus `$XDG_DATA_HOME` bzw. `$HOME`, nie über `~` in ssh (P24).
- **ssh-Optionen** in `sftp.args`: `-o UserKnownHostsFile=<Kestic-Datei> <~/.ssh/known_hosts>`, `-o StrictHostKeyChecking=yes` (ssh schreibt nie selbst), `-o UpdateHostKeys=no`, `-o BatchMode=yes` (keine Rückfragen), `-o ConnectTimeout=10`. Den Port nimmt restic aus der URL. Wie restic `sftp.args` zerlegt (Pfade mit Leerzeichen), prüft M5-S01 **[angenommen: Quoting wie in der Shell]**; geht das nicht, ruft Kestic ssh über `sftp.command` mit denselben Optionen auf. Tests setzen zusätzlich `-F <Test-ssh_config>` und `-o IdentitiesOnly=yes` über das Feature `test-harness` (Umgebungsvariable `KESTIC_TEST_SSH_CONFIG`, [test-strategy.md](test-strategy.md)).
- **Unbekannter Server:** Vor dem ersten Zugriff sucht Kestic den Server mit `ssh-keygen -F <name> -f <datei>` in jeder der drei Dateien (ein Aufruf je Datei; `<name>` = `host` bei Port 22, sonst `[host]:port`). Ohne Eintrag holt es die Schlüssel mit `ssh-keyscan -T 10 -p <port> -t ed25519,ecdsa,rsa <host>` und zeigt den ersten in dieser Reihenfolge mit SHA256-Fingerprint (§8.7). Nach Bestätigung schreibt der Daemon genau diesen Schlüssel als eine Zeile (`[host]:port typ schlüssel`, bei Port 22 `host typ schlüssel`, nicht gehasht) in die eigene Datei: neue Datei im selben Ordner, `fsync`, `rename`, Rechte 0600.
- **Geänderter Schlüssel:** Hat eine der drei Dateien für den Host einen anderen Schlüssel desselben Typs, ist das ein Fehler (`host_key_changed`) ohne Übersteuern; Kestic nennt die Datei mit dem alten Eintrag (AC-M5-01-7). Dasselbe gilt, wenn eine Datei den Host kennt, er aber nur noch Schlüssel anderer Typen zeigt (wie OpenSSH mit `StrictHostKeyChecking=yes`). Nichts wird geschrieben, ohne dass der Benutzer bestätigt: Stehen alle Einträge des Hosts nur in Kestics Datei und ist keiner `@revoked`, meldet der Test den neuen Schlüssel (den Typ im Konflikt, sonst den bevorzugten) mit beiden Fingerprints; nach Bestätigung (`ReplaceHostKey`) prüft der Daemon die Dateien erneut und ersetzt unter derselben Sperre nur die Zeilen dieses Hosts (laut `ssh-keygen -F`, auch gehashte; andere Namen einer gemeinsamen Zeile bleiben), mit demselben atomaren Schreiben wie beim Übernehmen. `~/.ssh/known_hosts` und die Systemdatei ändert Kestic nie; steht dort ein Eintrag, bleibt es beim Fehler (M6-S62).
- **Aufräumen:** Wird das letzte SFTP-Ziel auf Host und Port entfernt, löscht Kestic dessen Zeilen aus der eigenen Datei (AC-M5-01-8).

## restic-Bereitstellung

Gilt für die Erstinstallation und jedes Update des App-verwalteten restic (FR-33, FR-51, P21, P23); es gibt nur diesen einen Weg, nie `restic self-update`.

- **Quelle:** Release-Informationen von `https://api.github.com/repos/restic/restic/releases/latest` (Entwürfe und Vorabversionen zählen nicht); Assets nur über `https://github.com/restic/restic/releases/download/v<v>/…`. Weiterleitungen nur per HTTPS und nur auf echte Unterdomains von `githubusercontent.com` (z. B. `objects.githubusercontent.com`, nicht `evilgithubusercontent.com`); jeder andere Host bricht ab (AC-M5-06-11). Nur Test-Builds mit `test-trust-anchor` dürfen den Release-Mock per `http://127.0.0.1` ansprechen.
- **Vertrauensanker:** Der öffentliche Signatur-Schlüssel von restic ist als binärer Export im Code eingebettet, zusammen mit seinem Fingerprint `CF8F 18F2 8445 7597 3F79 D4E1 91A6 868B D3F7 A907`. Kestic schreibt den Schlüssel in eine temporäre Keyring-Datei und ruft `gpgv --keyring <datei> --status-fd 1 SHA256SUMS.asc SHA256SUMS` auf. Gültig ist nur eine Zeile `[GNUPG:] VALIDSIG`, deren letztes Feld (Fingerprint des Primärschlüssels; das erste Feld kann ein Unterschlüssel sein) genau dieser Fingerprint ist; `EXPKEYSIG`, `REVKEYSIG` oder `BADSIG` machen die Prüfung ungültig. Kestic nimmt nur ein `gpgv`, das nur root ändern kann: zuerst `/usr/bin/gpgv`, sonst eines aus dem `PATH`; ein `gpgv` im Benutzerordner könnte jede Signatur als gültig melden. Ohne ein solches `gpgv` bricht der Download mit Meldung ab (AC-M5-06-13).
- **Prüfung:** SHA-256 des Archivs (Crate `sha2`) gegen die Zeile des Asset-Namens in `SHA256SUMS`; entpacken (Crate `bzip2`); `version --json` des neuen Binarys muss die Release-Version melden und mindestens 0.18.0 sein (AC-M5-06-9).
- **Ablage:** `~/.local/share/kestic/restic` (Ordner 0700). Geschrieben wird eine temporäre Datei im selben Ordner, geprüft, auf 0755 gesetzt, mit `fsync`, dann per `rename` an den Zielnamen. Bei jedem Fehler bleibt das alte Binary unverändert, und die temporäre Datei wird gelöscht.
- **Nie während eines Laufs:** Laden und Prüfen laufen sofort. Nur das `rename` wartet, bis kein Lauf und keine Vorschau mit restic aktiv ist (Backup, Wartung, Restore, Metadaten, Vorschauen, Probeläufe). Ein Lauf, der während des Ersetzens starten will, wartet darauf. Gelöscht wird das App-Binary nur, wenn es nicht die aktive restic-Quelle ist und kein Lauf es benutzt; sonst lehnt Kestic sofort ab (`InUse`), ohne zu warten.
- **Test-Builds:** Release-URL, eingebetteter Schlüssel und Fingerprint sind nur mit dem Cargo-Feature `test-trust-anchor` von `kestic-core` austauschbar (Umgebungsvariablen `KESTIC_TEST_RELEASE_URL`, `KESTIC_TEST_SIGNING_KEY`, `KESTIC_TEST_SIGNING_FPR`). Die Integrationstests schalten es über ihre Dev-Abhängigkeit ein; `just deb` baut nie damit (AC-M5-06-10).
- **Release-Prüfung (FR-51, F20, nach dem MVP):** höchstens alle 7 Tage (über `Clock`), nur wenn die aktive Quelle das App-verwaltete restic ist (auch über «Automatisch») und «Wöchentlich nach neuen Versionen suchen» an ist. Ob eine Prüfung fällig ist, sieht der Daemon beim Start und danach einmal täglich nach. Ein einziger Abruf der Release-Informationen; Zeitpunkt und gesehene Version stehen in `history.db` (`app_state`); ein gescheiterter Abruf ändert den Zeitpunkt nicht. Eine neuere Version meldet der Daemon nur, wenn die Benachrichtigung «restic-Updates» an ist: Tray-Eintrag «restic <v> installieren» und Benachrichtigung mit derselben Aktion ([dbus-api.md](dbus-api.md)). Installiert wird nur nach Klick.

## Tech-Stack

Stand recherchiert am 2026-11-15. Entscheid: [ADR 0001](adr/0001-tech-stack-rust-cxx-qt-kirigami.md).

- **Workspace:** `core` (reines Rust, ohne Qt testbar mit `cargo test`) / `daemon` (inkl. Tray, Notifications, CLI `kestic secret get`) / `gui` (CXX-Qt + Kirigami QML) / `i18n` (gemeinsame Texte und Codes) / `test-support` (nur Dev-Abhängigkeit für Tests, nie im Paket). GUI-Schicht dünn, Logik in `core`.
- **Crates (gewählt gemäss [ADR 0001](adr/0001-tech-stack-rust-cxx-qt-kirigami.md)):** `notify-rust`, `ksni`, `zbus` (inkl. direktem `org.freedesktop.secrets`-Client), `cargo-deb`, `cxx-qt`, `cxx-kde-frameworks` (Git-Commit in `Cargo.toml`).
- **Grund der Wahl:** Der Maintainer reviewt Rust eher als C++; Compiler fängt bei agentisch geschriebenem Code viel ab.
- **Risiko:** CXX-Qt im Spike erfolgreich validiert ([verhalten/plattform-und-qualitaet.md](verhalten/plattform-und-qualitaet.md), M0-S03 bis M0-S11).
- **Abhängigkeits-Updates:** Renovate (`.github/renovate.json`) öffnet montags PRs für Crates (Minor/Patch gebündelt; die CXX-Qt-Crates und der Commit von `cxx-kde-frameworks` als eine Gruppe, weil `cxx-kde-frameworks` eine bestimmte CXX-Qt-Version voraussetzt), Toolchain mit `rust-version`, die Werkzeuge in `scripts/bootstrap.sh` (ausser der restic-Mindestversion), das Basis-Image des CI-Images, GitHub Actions und die Showcase-Seite; die Übersicht steht im Issue «Dependency Dashboard». Es gibt keine gesperrten Versionen ausser typescript `<7`: Ob eine Kombination passt, entscheidet `just verify`. Patch-, Digest-, Lockfile- und Minor-Updates ab 1.x mergt Renovate nach grünen Pflicht-Checks selbst; Majors, `0.x`-Minors und restic, rest-server und rclone prüft ein Mensch ([decisions.md](decisions.md), Zeile «Renovate: Automerge»).

**Grundlagen:**

- KDE dokumentiert «Kirigami mit Rust» offiziell über **CXX-Qt** (KDAB). Gewählt ist `cxx-qt` 0.10 (inkl. `cxx-qt-lib-extras` für `QApplication` + `org.kde.desktop`). Quellen: [Setup Rust](https://develop.kde.org/docs/getting-started/kirigami/setup-rust/), [Rust bei KDE](https://develop.kde.org/docs/getting-started/rust/).
- KF6-Bindings `cxx-kde-frameworks` (KDE Invent, als Git-Abhängigkeit auf einem Commit): genutzt für KI18n; Bindings für KNotifications, KStatusNotifierItem, Solid, KIO, KConfig sind nicht genutzt/nicht belegt. Quelle: [Rust bindings](https://develop.kde.org/docs/getting-started/rust/rust-bindings/).
- System-Integration ohne KF-Bindings über D-Bus in reinem Rust (Versionen bei der Wahl; aktuelle in `Cargo.toml` und `Cargo.lock`):

| Zweck | Crate | Version |
| --- | --- | --- |
| Benachrichtigungen (`org.freedesktop.Notifications`) | `notify-rust` | 4.19.0 |
| Tray-Icon (StatusNotifierItem) | `ksni` | 0.3.7 |
| Secret Service (`org.freedesktop.secrets`, KWallet, GNOME Keyring) | direkter Client via `zbus` | 6.3.0 |
| D-Bus allgemein (logind, UPower, NetworkManager, UDisks2, systemd, Portal) | `zbus` | 6.3.0 |
| `.deb`-Paket | `cargo-deb` | 3.8.0 |
| Qt-Brücke | `cxx-qt` | 0.10.0 |
| Systemaufrufe ohne `unsafe` (`access(W_OK)`, uid des Benutzers beim Restore) | `rustix` (Features `fs`, `process`) | 1.1 |
| `SIGTERM` im Daemon abfangen (Logout, `kill`) ohne eigenen `unsafe`-Handler | `signal-hook` | 0.4 |

**Packaging-Fallstricke (`.deb`):** Gebaut wird gegen die Qt-/KF-Version des Build-Systems → `dpkg-shlibdeps` leitet Mindestversionen aus den genutzten Symbolen ab; die Qt-Mindestversion (6.10) steht deshalb von Hand in `Depends`; ein nicht erfüllbares `Recommends: paket (>= x)` überspringt apt ohne Fehler (geprüft mit `apt-get -s install`); App-ID im Reverse-DNS-Format einer eigenen Domain bzw. `io.github.<owner>.<App>`, `org.kde.*` ist offiziellen KDE-Projekten vorbehalten.

## Code-Struktur

Verbindliche Ablage neuer und aufgeteilter Module über alle Meilensteine. Begründung: [ADR 0011](adr/0011-code-nach-fachbereichen.md). Stabil nach aussen ist nur das D-Bus-Interface ([dbus-api.md](dbus-api.md)); die API von `core` ändert sich mit jedem Umbau, `daemon` und `gui` ziehen nach.

| Art | Ablage | Hinweis |
| --- | --- | --- |
| D-Bus-Methode | `daemon/src/service/<modul>.rs` oder, in einem Bereich, `daemon/src/service/<bereich>/<modul>.rs` + `daemon/src/dbus_server.rs` + `daemon/src/dbus_api.rs` | `service.rs` nur als dünner Einstieg bzw. Modul-Verteiler; Bereiche siehe unten |
| Fachlogik | `core/src/<modul>.rs` oder, in einem Bereich, `core/src/<bereich>/<modul>.rs` | in der GUI nur Aufrufe, keine Geschäftslogik; Bereiche siehe unten |
| Gemeinsame Texte und Codes | `i18n/src/` (Crate `kestic-i18n`) | nur was Daemon und GUI beide brauchen; Regel in [dbus-api.md](dbus-api.md) §Texte und Übersetzungen |
| GUI-Modell | `gui/src/<bereich>/<modell>.rs` | pro Modell eine Datei statt monolithischem `models.rs`; Ausnahme: die CXX-Qt-Brücken (`#[cxx_qt::bridge]`) aller Modelle stehen in `gui/src/models.rs`, weil cxx-qt-build 0.10 die Rust-Dateien eines QML-Moduls nur aus einem Ordner nimmt (QTBUG-93443); mit einer neueren cxx-qt erneut prüfen |
| Dialog / Seite | eigene QML-Datei unter `gui/src/<bereich>/` | nicht inline in `Main.qml`; jede QML-Datei importiert `net.daester.kestic`, denn ohne diesen Import findet QML die Typen des eigenen Moduls nur im Ordner der Datei selbst |
| Gemeinsame Test-Fixture | `test-support/src/<bereich>.rs` (Crate `kestic-test-support`, `publish = false`) | nur als `dev-dependency`; privater Session-Bus, Headless-Keyring, GUI-Smoke-Harness, Testwerkzeuge, erzeugte Testpasswörter (`password.rs`), Vorlage-Repos (`repo_template.rs`). Keine Test-Hooks im Produktivcode: Tests ersetzen Abhängigkeiten über Konstruktoren und Konfiguration (z. B. `DaemonRunConfig.secret_store`) oder über echte Dienste auf dem isolierten Bus. Test-Harness im GUI-Binary (Smoke-Szenen, synthetische Eingaben, `--simulate-status`) nur mit dem Cargo-Feature `test-harness`, nie im `.deb` |

**Bereiche:** Module desselben Bereichs liegen ab drei Dateien in einem Ordner `<bereich>/` neben der Wurzel `<bereich>.rs` (kein `mod.rs`); einzelne Module bleiben flach. Eine neue Wurzel enthält nur `mod`-Zeilen. Bereichsnamen kommen aus dem [Glossar](glossary.md) und sind in `core`, Daemon und GUI gleich. Ein Bereich hat eine klare Abgrenzung; Sammelordner, deren Name nichts über den Inhalt sagt (`app`, `misc`, `utils`), gibt es nicht. So ist `state` im Daemon ein Bereich: der Zustand, den der Daemon hält, zwischenspeichert und über `StatusChanged` und den Tray veröffentlicht. Sichtbarkeit: Was nur seine Datei braucht, ist privat; was nur sein Bereich braucht, ist `pub(super)`; was nur `core` braucht, ist `pub(crate)`. `pub` ist, was Daemon, GUI, `i18n`, `test-support` oder die Tests unter `core/tests/` brauchen, ausserdem was nur Unit-Tests oder nur eine Feature-Konfiguration brauchen (sonst meldet der Compiler toten Code). `#![warn(unreachable_pub)]` in `core/src/lib.rs` meldet `pub`, das sein Modul nicht erreicht. Pfade: Funktionen und Konstanten werden über ihr importiertes Elternmodul angesprochen (`use crate::destination::generic;` → `generic::missing_credentials(…)`), Typen, Traits und Makros mit ihrem Namen importiert, Varianten über ihren importierten Enum. Ein Pfad mit mehr als drei Segmenten steht nur in `use`-Zeilen oder wo ein Name sonst mehrdeutig wäre. Im ganzen Workspace, Tests eingeschlossen, prüft das `clippy::absolute_paths` (`[workspace.lints.clippy]`) mit `absolute-paths-max-segments = 3` aus `clippy.toml`. Ausgenommen sind nur Pfade in die Crate `cxx` (`absolute-paths-allowed-crates`): `#[cxx::bridge]` schreibt die Typen seiner Signaturen als `::cxx::…` mit dem Span der Quelle, wo kein `use` sie kürzen kann.

| Bereich | Module in `core/src/<bereich>/` |
| --- | --- |
| `backup` | `dry_run`, `input`, `progress`, `retention`, `run`, `snapshots`, `source` |
| `destination` | `connect`, `credentials`, `generic`, `input`, `known_hosts`, `local`, `probe`, `probe_classify`, `repo_identity`, `s3`, `setup`, `sftp`, `sftp_probe`, `types`, `update` |
| `keys` | `files`, `flow`, `flow_ops`, `flow_types`, `list`, `password`, `recovery_kit`, `runner`, `secret_text`, `write_refusal` |
| `process` | `bounded_command`, `child_guard`, `child_registry`, `hardening`, `pipe`, `watchdog` |
| `restic` | `classify`, `command`, `command_kinds`, `exec`, `gate`, `install`, `redaction`, `release` |
| `restore` | `mount`, `plan`, `preview`, `target` |
| `retention` | `form`, `policy`, `sim`, `timeline` |
| `run` | `errors`, `history`, `log`, `model` |
| `schedule` | `form`, `scheduler`, `types` |
| `snapshot` | `delete`, `diff`, `find`, `foreign_cleanup`, `list`, `ls`, `presence`, `query_list`, `types` |

| Bereich | Module in `daemon/src/service/<bereich>/` |
| --- | --- |
| `backup` | `previews`, `runner` |
| `destination` | `availability`, `connect`, `host_keys`, `update` |
| `restore` | `mount`, `preview`, `runner`, `snapshot_queries`, `snapshots` |
| `run` | `progress`, `supervision` |
| `state` | `cache`, `claims`, `ephemeral`, `summary` |

In der GUI liegen die Modelle, Texte und QML-Dateien einer Seite im Ordner ihres Bereichs; die Grenze von drei Dateien zählt die QML-Dateien mit. Neben den Bereichen aus dem Glossar hat die GUI `window` (Hauptfenster, Kopfzeile, Fenster-Dialoge), `wizard` (Assistenten), `settings` (Einstellungen) und `shared` (Bausteine, die mehrere Seiten nutzen, und die Zeilen der Listenmodelle). Die Teile von `KesticApp` bleiben in `gui/src/backend/<modul>.rs`, weil sie private Felder und Helfer von `backend.rs` nutzen; `backend.rs` ist darum keine reine `mod`-Wurzel. Ein Bereich mit `–` hat keine Wurzel und enthält nur QML-Dateien. Die C++-Dateien der Smoke-Szenen liegen in `gui/src/smoke/` neben `smoke.rs`. Jede QML-Datei liegt in einem Bereich dieser Tabelle.

| Bereich | Module in `gui/src/<bereich>/` |
| --- | --- |
| `backend` | `backups`, `daemon_call`, `destinations`, `diagnostics`, `file_chooser`, `forms`, `handbook`, `previews`, `restic_install`, `restore`, `revisions`, `schedules`, `state`, `system_settings`, `window` |
| `backup` | `backups_model`, `dto_builders`, `retention_texts`, `retention_timeline_view`, `summary_texts` |
| `destination` | `destination_input`, `destinations_model` |
| `overview` | `announcements`, `overall_text` |
| `restore` | `restore_backups_model`, `restore_groups_model`, `restore_preview_model`, `restore_snapshots_model`, `snapshot_browse_model`, `snapshot_diff_model`, `snapshot_query`, `snapshot_search_model` |
| `run` | `run_log_texts`, `run_logs_model`, `run_texts`, `runs_model` |
| `settings` | `restic_install_view`, `restic_section_view` |
| `shared` | `rows` |
| `window` | – |
| `wizard` | – |

**Unit-Tests** eines Moduls `x.rs` stehen in `x/tests.rs` und werden mit `#[cfg(test)] mod tests;` eingebunden, ohne `#[path]`. Ein Ordner `x/` neben `x.rs`, der nur `tests.rs` und Dateien enthält, die `x.rs` einbindet (etwa mit `include_bytes!`), ist kein Bereich.

**Grössengrenzen ohne Ausnahmen (NFR-12, durch `just verify` erzwungen):**

- **Funktionslänge:** Clippy-Lint `too_many_lines` mit Schwelle 150 Zeilen in `clippy.toml`.
- **Dateigrösse:** Maximal 1500 Zeilen pro `.rs`-, `.qml`- und `.cpp`-Datei unter `src/` (ohne Tests und generierten Code), geprüft durch `just verify`.

## Schlüsselbehandlung

Entscheid vom 2026-11-26 ([decisions.md](decisions.md)). Ein Fehler beim Ändern von Keys kann den Zugang zu den Backups kosten. Jeder Ablauf, der `key add` oder `key remove` aufruft (Kit erzeugen und erneuern, Verbinden mit der Recovery-Passphrase, ein künftiges Passwort ändern im Repo, FR-41), hält darum fünf Regeln ein; jede wird durch einen simulierten Fehler an ihrem Schritt geprüft (AC-M6-02-10 bis -14, für S03, S06 und S10 je eigener Test):

1. **Erst hinzufügen, dann entfernen:** Jedes `key add` liegt im Ablauf vor jedem `key remove`; scheitert `key add`, wird nichts entfernt.
2. **Neuen Key prüfen:** Der neue Key wird mit einem echten `restic snapshots` geprüft, bevor irgendetwas entfernt wird.
3. **Neues Passwort gesichert:** Das neue Passwort steht im Passwortspeicher (Alltags-Passwort) bzw. der Benutzer hat das Kit als «sicher aufbewahrt» bestätigt (Recovery-Key), bevor ein alter Key entfernt wird.
4. **Key-ID vor `key remove` prüfen:** Unmittelbar davor liest Kestic `restic key list` und vergleicht die ID und ihre Rolle; der Key, mit dem Kestic gerade auf das Repo zugreift, wird nie entfernt.
5. **Letzter funktionierender Key:** Es bleibt immer mindestens ein Key übrig, der im selben Ablauf nachweislich funktioniert hat.

Neue Passwörter erhält restic nur per `--new-password-file` (P37).

Umsetzung (Halt #242, Entscheide der Maintainer):

- **Identität eines Keys:** `key list --key-hint <id>` mit einem Passwort markiert `<id>` genau dann als `current`, wenn dieser Key mit dem Passwort öffnet. Vor jedem `key add` darf kein Key das neue Passwort haben (`key list` mit ihm endet mit Exit 12). Danach ist jeder Key, der mit dem neuen Passwort öffnet, einer dieses Ablaufs.
- **Abgleich nach jedem `key add`:** Nach jedem Versuch, auch einem gescheiterten oder beendeten, stellt Kestic fest, was restic gespeichert hat: Neue IDs gegenüber der Liste davor, die mit dem neuen Passwort öffnen, gehören dem Ablauf; Duplikate werden unter denselben Regeln entfernt; ein fremder neuer Key bleibt. Nur Exit 12 erlaubt einen weiteren Versuch; jede andere Antwort heisst «nicht prüfbar».
- **Prüfung beim Entfernen:** `key remove` prüft im selben Aufruf erneut: `snapshots` mit jedem bleibenden Key (über `--key-hint`), eine frische `key list` mit voller 64-Hex-ID, Rolle (beim alten Recovery-Key `user@host` gleich und `created` plausibel: Abstand ein Vielfaches von 15 Minuten bis 14 Stunden), nie der Key des gespeicherten Passworts.
- **Zeitlimits:** `key add` und `key remove` 5 Minuten, Prüfungen 2 Minuten (eigene Grenzen statt der 15 s der Verbindungsprüfung); danach SIGTERM an die Prozessgruppe, SIGKILL nach 5 s, dann der Abgleich.
- **Umgebung:** Ein Schritt erhält genau eine Passwortquelle (`RESTIC_PASSWORD_COMMAND` oder `--password-file`); `RESTIC_PASSWORD*`, `RESTIC_KEY_HINT`, `RESTIC_FROM_*`, `RESTIC_REPOSITORY*`, `RESTIC_CACERT` und `RESTIC_TLS_CLIENT_CERT` des Aufrufers werden entfernt.
- **Dateien:** Passwortdateien unter `$XDG_RUNTIME_DIR/kestic/pw/` (0700, Datei 0600, nie überschrieben, nach dem Schritt gelöscht), Ablauf-Datensätze ohne Secret unter `$XDG_RUNTIME_DIR/kestic/key-flows/`. Ohne nutzbares `$XDG_RUNTIME_DIR` läuft kein Schlüssel-Ablauf. Beim Start liest der Daemon zuerst die Datensätze und löscht dann Passwortdateien von Prozessen, die nicht mehr laufen.
- **Speicher:** Passphrase und neue Passwörter liegen in einem Typ ohne `Debug`/`Display`/`Serialize`/`Clone`, der beim Freigeben mit `zeroize` überschrieben wird. Der Daemon ist nicht dumpbar (`PR_SET_DUMPABLE=0`, `RLIMIT_CORE=0`). Bei einem Fehler an irgendeinem Schritt bleiben alle bestehenden Keys unverändert, und Kestic meldet, was nicht geklappt hat ([verhalten/schluessel.md](verhalten/schluessel.md), AC-M6-02-10 bis -14).

## Bedrohungsmodell (F18)

Was Kestic schützt: die Vertraulichkeit der gesicherten Daten, die Secrets (Alltags-Passwort, Recovery-Passphrase, Backend-Credentials) und den Zugang zu den Backups. Die Verschlüsselung selbst leistet restic (clientseitig, authentifiziert); Kestic sorgt dafür, dass Passwörter und Credentials auf dem Weg zu restic nicht offenliegen und keine Bedienung den Zugang kostet.

### Angreifermodell

- **Andere Benutzer des Rechners:** lokale Konten ohne Root-Rechte. Sie sehen die Argumente fremder Prozesse (`/proc/<pid>/cmdline`), nicht aber deren Umgebung (`/proc/<pid>/environ`), den Secret Service oder Dateien mit Rechten 0600 bzw. Ordner mit 0700 eines anderen Benutzers.
- **Prozesse desselben Benutzers:** jede Anwendung, die unter demselben Konto läuft, auch eine bösartige. Sie hat dieselben Rechte wie Kestic.
- **Betreiber oder Mitleser des Ziels bzw. des Netzwerks:** der Betreiber des REST-, SFTP-, S3- oder Cloud-Ziels sowie wer den Netzwerkverkehr dorthin mitliest oder verändert.
- **Finder oder Besitzer eines Backup-Datenträgers:** wer eine externe Platte mit einem Repository findet, stiehlt oder sonst in die Hand bekommt.

### Grenzen

- **Explizit akzeptiert:** Prozesse desselben Benutzers können Secrets lesen (Secret Service, `kestic secret get`, `/proc/<pid>/environ` für Backend-Credentials per Env, NFR-02). Unter demselben Konto gibt es keine Grenze, die Kestic durchsetzen könnte; der Secret Service gibt die Secrets einer entsperrten Collection jedem Prozess der Session heraus. Die Recovery-Passphrase liegt nur während eines Ablaufs im Daemon und geht einmal über den Session-D-Bus (sichtbar für Prozesse desselben Benutzers, etwa über einen D-Bus-Monitor, und im Speicher der GUI). Ein Backend kann das Schreiben eines beendeten `key add` noch nach dem Abgleich abschliessen; der späte Key erscheint dann als «nicht zugeordnet».
- **Root auf dem Rechner:** Wer Root-Rechte hat, liest Speicher, Secrets und Daten aller Benutzer; davor schützt Kestic nicht.
- **Physischer Zugriff auf einen entsperrten Rechner:** Wer an einer entsperrten Sitzung sitzt, handelt als der Benutzer (Daten wiederherstellen, Secrets lesen, Ziele ändern); davor schützt Kestic nicht. Sperre und Festplattenverschlüsselung des Rechners liegen ausserhalb von Kestic.
- **Herkunft von restic:** Kestic vertraut dem Release-Schlüssel von restic und dem System-restic bzw. einem eigenen Pfad, den der Benutzer wählt.

### Risiken und Bewertung

Bewertung qualitativ (gering, mittel, hoch). Eintrittswahrscheinlichkeit und Schaden gelten ohne die Gegenmassnahme; das Restrisiko bewertet, was mit ihr bleibt.

| Risiko | Angreifer | Eintrittswahrscheinlichkeit | Schaden | Gegenmassnahme | Restrisiko |
| --- | --- | --- | --- | --- | --- |
| Kit-Datei mit Recovery-Passphrase im Klartext wird gelesen (F8) | Prozesse desselben Benutzers, andere Benutzer des Rechners, Finder eines Datenträgers, wer die Datei sonst erhält | mittel (die Datei wird bewusst exportiert und aufbewahrt) | hoch: Zugang zu allen Backups des Ziels | Hinweistext beim Export («Enthält das Passwort im Klartext …»), Warnung beim Speichern in eine Quelle eines Backups (Kopie danach löschen), Datei mit Rechten 0600 unabhängig von der umask, eine bestehende Datei wird nicht überschrieben (AC-M6-03-8), Kestic speichert die Passphrase nicht, nur die Key-ID; «Kit erneuern» entfernt den alten Recovery-Key (FR-35) | mittel: Ablage der Datei liegt beim Benutzer (Kopien, Ausdrucke, Datenträger) |
| Export-Script verrät Secrets (F16) | wer das Script erhält oder liest | mittel (das Script ist zum Weitergeben und Aufbewahren gedacht) | hoch: Repo-Passwort oder Backend-Credentials | Script enthält keine Secrets, fragt sie ab (`read -s`) bzw. setzt Platzhalter; kein `kestic secret get` (FR-24) | gering: Adresse, Quellen und Ausschlüsse bleiben lesbar |
| Secrets in argv, Logs oder Config | andere Benutzer des Rechners (argv), wer Logs oder Config erhält (z. B. in einem Fehlerbericht) | hoch ohne Gegenmassnahme (argv ist für alle Benutzer lesbar) | hoch: Repo-Passwort oder Backend-Credentials | Repo-Passwort nur über `RESTIC_PASSWORD_COMMAND` → `kestic secret get`, Backend-Credentials nur per Umgebung im Kindprozess, nie in Logs oder Config (NFR-02); neue Passwörter über `--new-password-file` auf eine 0600-Datei in `$XDG_RUNTIME_DIR/kestic/`, sofort danach gelöscht (P37) | gering: Prozesse desselben Benutzers sehen die Umgebung (akzeptiert, Grenzen) |
| Manipuliertes restic-Binary beim Download | Mitleser des Netzwerks, kompromittierter Download-Server | mittel (Download über das Netz) | hoch: fremder Code mit allen Secrets und Daten | nur von GitHub, `SHA256SUMS` + PGP-Signatur über `gpgv` mit eingebettetem Schlüssel und Fingerprint, Updates auf demselben Weg, atomar ersetzen (FR-33, «restic-Bereitstellung») | gering: kompromittierter Release-Schlüssel von restic (Grenzen) |
| Unbekannter oder geänderter SFTP-Server (Man-in-the-Middle) | Mitleser des Netzwerks | gering | mittel: Backups gehen (verschlüsselt) an einen fremden Server statt ans Ziel; die Anmeldung mit SSH-Schlüssel verrät den Schlüssel nicht | Fingerprint vor dem ersten Zugriff bestätigen, geänderter Schlüssel ohne Übersteuern, `~/.ssh/known_hosts` bleibt unverändert («SFTP und Host-Schlüssel») | gering: Benutzer bestätigt einen falschen Fingerprint ohne Abgleich |
| Unverschlüsselte Verbindung zu einem REST-Server (`http`) | Mitleser des Netzwerks | mittel (nur, wenn der Benutzer `http` einträgt) | mittel: Backend-Credentials lesbar; Inhalte bleiben durch restic verschlüsselt | Hinweis «unverschlüsselte Verbindung» im Formular des REST-Servers | gering: Benutzer behält `http` bewusst |
| Umgebungsvariablen des generischen Formulars überschreiben Kestics Übergabe | Benutzer selbst oder eine eingefügte fremde Anleitung | gering | hoch: falsches Repo, fremdes Passwortprogramm oder fremde Bibliotheken im restic-Prozess | Namen wie `RESTIC_PASSWORD*`, `RESTIC_REPOSITORY*`, `RESTIC_KEY_HINT`, `PATH`, `HOME`, `LD_*` weist `core` ab (AC-M5-03-7); geerbte Credentials und Zertifikate entfernt Kestic aus der Umgebung von restic (AC-M5-03-9) | gering |
| Gefundener oder gestohlener Backup-Datenträger | Finder oder Besitzer eines Backup-Datenträgers | mittel (externe Platten gehen verloren) | mittel: ohne Passwort nur Metadaten (Anzahl und Grösse der Dateien des Repos, Zeitpunkte) | restic verschlüsselt das Repository; das Passwort liegt nicht auf dem Datenträger, Warnung beim Speichern der Kit-Datei in eine Quelle eines Backups (Kopie danach löschen, F8) | mittel: schwaches Alltags-Passwort lässt sich offline erraten |
| Betreiber des Ziels liest, verändert oder löscht Backups | Betreiber des Ziels | gering (Lesen, Verändern), mittel (Ausfall, Löschen) | hoch: Verlust der Backups | restic verschlüsselt und authentifiziert die Daten clientseitig; Prüfen (`restic check` ohne Daten lesen, FR-11) erkennt fehlende oder unstimmige Teile des Repos, veränderte Inhalte weist restic beim Entschlüsseln zurück (authentifizierte Verschlüsselung); Statusmeldung, wenn das Ziel nicht erreichbar ist | mittel: Löschen, Ausfall oder Zurücksetzen auf einen älteren, in sich stimmigen Stand verhindert bzw. erkennt Kestic nicht |
| Zugangsverlust beim Ändern von Keys | Fehler in Kestic, Abbruch oder Fehler mitten im Ablauf (kein Angreifer) | gering | hoch: kein Zugang mehr zu den Backups | die fünf Regeln des Schlüssel-Schreibpfads (AC-M6-02-10 bis -14, «Schlüsselbehandlung»): (1) Erst hinzufügen, dann entfernen; (2) Neuen Key prüfen mit `restic snapshots`; (3) Neues Passwort gesichert im Passwortspeicher bzw. Kit als «sicher aufbewahrt» bestätigt; (4) Key-ID vor `key remove` prüfen: ID und Rolle gegen `restic key list`, nie den aktuell genutzten Key; (5) Letzter funktionierender Key: Es bleibt immer mindestens ein Key übrig, der im selben Ablauf nachweislich funktioniert hat. Bei einem Fehler bleiben alle bestehenden Keys unverändert | gering: Benutzer verliert Alltags-Passwort und Kit zugleich |
