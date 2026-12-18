# Manuelle Abnahme

Prüfungen, die ein Mensch auf dem Referenzsystem (TUXEDO OS mit Plasma) machen muss: alle ACs mit «Test: manuell» (auch kombiniert mit automatisierten Ebenen) und die manuellen Exit-Kriterien je Meilenstein. Der genaue Wortlaut steht im jeweiligen AC; Teil von [verhalten/index.md](verhalten/index.md).

## Ablauf und Testkarten-Format

- **Nie selbst abhaken:** Offene `- [ ]`-Einträge erst auf `[x]` setzen, wenn die prüfende Person das beobachtete Verhalten ausdrücklich bestätigt.
- **Vorlauf und Kopfdaten:** Vor der Prüfung sicherstellen, dass `just verify` grün ist, das nötige Artefakt (`cargo build --bin kestic` oder `just deb` samt Pfad) nennen und Tag/Commit-SHA sowie Systemdaten (OS, Plasma/Qt, restic-Version) festhalten.
- **Testkarten-Format je AC** (Einzelpunkte oder kleine logische Gruppen, bei mehreren Punkten als interaktive Kachel-Checkliste):
  1. **AC-ID & Kurz-Ziel** – welches Risiko oder Verhalten geprüft wird.
  2. **Voraussetzung** – `.deb`, Test-Repository, saubere Config oder Systemeinstellung (nie echte Benutzerdaten gefährden; temporäre Systemänderungen am Ende zurücksetzen).
  3. **Exakte Schritte** – kopierbare Befehle und genaue Plasma-Klickpfade (inkl. `kcmshell6 <modul>`).
  4. **Erwartetes Ergebnis** – präzise, was passieren soll und was *nicht* passieren darf.
  5. **Rückfrage & Aufräumen** – konkrete Bestätigung, Terminal-Ausgabe oder Screenshot anfragen und an das Zurücksetzen geänderter Einstellungen erinnern.
- **Triage:** Jedes gefundene Problem sofort als **Abnahme-Blocker** (vor Meilenstein-Abschluss beheben) oder **Folge-Issue** (nicht blockierend / eigener Scope) einordnen.

## M0 Spike

Quelle: [verhalten/plattform-und-qualitaet.md](verhalten/plattform-und-qualitaet.md)

- [x] **AC-M0-02-1** – wenn `scripts/bootstrap.sh` läuft, dann sind vorhanden: Rust-Toolchain gemäss `rust-toolchain.toml`, restic 0.18.0 und aktuell, `rest-server`, `rclone` ≥ 1.65 (offizielles Release, nicht Ubuntu-Paket 1.60.1), `sshd`; jedes heruntergeladene Binary per SHA256 geprüft, restic zusätzlich per PGP, rest-server und rclone zusätzlich per PGP, sofern der Spike-Bericht eine veröffentlichte Signatur festhält
- [x] **AC-M0-02-6** – dann nennt der Spike-Bericht für rest-server und rclone je «signiert (PGP)» oder «nur SHA256», und `bootstrap.sh` prüft genau so
- [x] **AC-M0-03-1** – dann stehen die CXX-Qt-Crates in `Cargo.toml` auf derselben Version, `Cargo.lock` löst sie gleich auf, und ADR-0001 begründet die Wahl zwischen 0.8.1 und 0.10.0
- [x] **AC-M0-05-1** – wenn es auf TUXEDO installiert wird, dann: `Depends` enthält `qml6-module-org-kde-kirigami (>= 6.24)`, `qml6-module-org-kde-kirigamiaddons-datetime (>= 1.11)`, `qml6-module-org-kde-kirigamiaddons-tableview (>= 1.11)`; `Recommends` `restic (>= 0.18.0)`; `kestic.notifyrc` liegt unter `/usr/share/knotifications6/`; die App startet aus dem Startmenü; `/etc/xdg/autostart/<app-id>.daemon.desktop` mit `Exec=kestic daemon --autostart` ist vorhanden
- [x] **AC-M0-05-2** – wenn `apt remove` läuft, dann ist `/etc/xdg/autostart/<app-id>.daemon.desktop` als Conffile noch da, enthält `TryExec=/usr/bin/kestic`, und beim nächsten Login startet kein Kestic-Prozess
- [x] **AC-M0-05-3** – wenn `apt purge` läuft, dann ist `/etc/xdg/autostart/<app-id>.daemon.desktop` weg; ein Benutzer-Override mit `Hidden=true` in `~/.config/autostart` darf bleiben (wirkungslos ohne Systemeintrag)
- [x] **AC-M0-08-1** – dann nennt ADR-0001 genau ein Secret-Backend für automatisierte Tests (headless Keyring in `dbus-run-session` oder Datei-Backend hinter dem Secret-Trait) mit Begründung
- [x] **AC-M0-10-1** – wenn die PowerDevil-Inaktivitätszeit abläuft, dann geht das Laptop nicht in den Ruhezustand; Ergebnis im Abschnitt «Spike-Kriterien und offene Prüfungen» unten
- [x] **AC-M0-11-2** – wenn er über `org.kde.JobViewServerV2.requestView` (zbus, aus Rust) eine Fortschrittsanzeige anmeldet und Fortschritt meldet, dann zeigt Plasma den Fortschritt mit «Abbrechen» im Benachrichtigungsbereich
- [x] **AC-M0-11-3** – wenn zwischen hellem und dunklem Farbschema gewechselt wird, dann passt sich die Icon-Farbe an
- [x] **AC-M0-11-4** – wenn der Benutzer in den Systemeinstellungen ein Ereignis abschaltet, dann kommt dafür kein Popup mehr; Ergebnis (wirkt / wirkt nicht) im Spike-Bericht
- [x] **AC-M0-11-5** – wenn er den SNI-Status von `Active` auf `Passive` und zurück setzt, dann wandert das Icon in den ausgeklappten Bereich und bei `Active` wieder sichtbar ins Panel
- [x] **AC-M0-11-6** – wenn ausgelöst, dann öffnet sich jeweils das richtige Modul der Systemeinstellungen; Modulnamen im Spike-Bericht
- [x] **AC-M0-11-8** – wenn Ctrl+Shift+B gedrückt wird, dann löst es «Jetzt sichern» aus; ein Konflikt mit einem globalen Plasma-Kürzel ist im Spike-Bericht festgehalten oder ausgeschlossen

## M1 Walking Skeleton

Quelle: [verhalten/zeitsteuerung.md](verhalten/zeitsteuerung.md), [verhalten/oberflaeche.md](verhalten/oberflaeche.md), [verhalten/plattform-und-qualitaet.md](verhalten/plattform-und-qualitaet.md)

- [x] **AC-M1-09-5** – dann beschreibt `docs/spec/dbus-api.md` alle Methoden und Signale von v1, darunter `ManualRunBlocked`
- [x] **AC-M1-11-3** – wenn «Kestic beenden…», dann zuerst Warnung «Geplante Backups laufen erst wieder, wenn Kestic gestartet ist», Daemon endet erst nach Bestätigung
- [x] **AC-M1-11-5** – wenn der Tray abgefragt wird, dann Status `läuft` mit Fortschritt
- [x] **AC-M1-13-3** – wenn nur mit Tastatur bedient (Tab, Enter, Esc), dann sind alle Felder und Knöpfe erreichbar und auslösbar
- [x] **AC-M1-17-3** – wenn `.deb` installiert, Session neu gestartet und je ein Backup Lokal und REST manuell ausgeführt wird, dann laufen beide durch, auch bei geschlossenem Hauptfenster
- [x] **AC-M1-17-4** – wenn `apt remove` und Session-Neustart, dann ist `/etc/xdg/autostart/<app-id>.daemon.desktop` noch da mit `TryExec=/usr/bin/kestic`, und kein Kestic-Prozess startet
- [x] **AC-M1-17-5** – wenn `apt purge`, dann ist der Autostart-Eintrag unter `/etc/xdg/autostart` weg
- [x] **Exit-Kriterium** – Manuelle Abnahme: Tray, Notification, Look & Feel des Hauptfensters (Tab-Leiste, Zustandsleiste, Listen, Formulare).

## M2 Backup-Konfiguration

Quelle: [verhalten/backup.md](verhalten/backup.md)

- [x] **AC-M2-02-4** – wenn nur Tastatur (Tab, Enter, Leertaste, Esc), dann Regel hinzufügen, ändern, entfernen, speichern möglich; jedes Bedienelement mit zugänglichem Namen
- [x] **AC-M2-06-4** – wenn nur Tastatur, dann Felder, Vorlagen, Vorschau und Bestätigung erreichbar
- [x] **AC-M2-11-3** – (manuell) – Verständlichkeit von Ausschluss- und Aufbewahrungs-Editor durch eine Person ohne restic-Kenntnisse geprüft
- [x] **Exit-Kriterium** – Manuelle Abnahme: Verständlichkeit von Ausschluss- und Aufbewahrungs-Editor.

## M3 Automatisierung

Quelle: [verhalten/zeitsteuerung.md](verhalten/zeitsteuerung.md)

- [x] **AC-M3-08-4** – wenn ein geplanter Lauf läuft, dann zeigt das Tray Status und Fortschritt, danach steht der Lauf in der Historie
- [x] **AC-M3-09-4** – (F9, manuell) – Deckel schliessen während eines echten Laufs; nach dem Aufwachen läuft das Backup weiter bzw. neu an; PowerDevil verhindert den automatischen Ruhezustand bei Inaktivität während eines Laufs
- [x] **AC-M3-12-2** – wenn dort abgebrochen, dann endet der Lauf mit `abgebrochen`
- [x] **AC-M3-14-6** – wenn nur Tastatur, dann alle Felder erreichbar, jedes Bedienelement mit zugänglichem Namen
- [x] **Fortschritt beim Sichern** – wenn ein Backup läuft und restic noch Dateien sucht, dann zeigen Karte, Backup-Detail und Fortschrittsanzeige im Benachrichtigungsbereich einen Balken ohne festen Endpunkt und keine Prozentzahl; danach Prozent ohne Rücksprung ([restic-integration.md](restic-integration.md) «Fortschritt beim Sichern»)
- [x] **Exit-Kriterium** – Ein Backup läuft eine Woche lang nach Zeitplan auf dem Laptop (parallel zu M4/M5 möglich), inkl. Akku/Netzwechsel und Suspend (manuelle Abnahme). Vom Maintainer am 2026-11-22 auf vier Tage verkürzt (19.–22.11.) und abgenommen: geplante Läufe pünktlich, Nachholen nach Ausfall des Daemons, «wartet: Netzstrom» bis zum Einstecken, Netzwechsel per Hotspot und Suspend (siehe oben), Wartung in der Warteschlange nach dem Backup, Neustart des Daemons nach Paket-Updates.
- [x] **Exit-Kriterium** – Manuelle Abnahme: Deckel zu während Lauf, PowerDevil/Portal-Inhibit, Hotspot.

## M4 Restore

Quelle: [verhalten/wiederherstellen.md](verhalten/wiederherstellen.md)

Vorbereitung für alle Punkte: `.deb` aus dem Abschluss-PR installieren (`just deb`, dann `sudo apt install ./target/debian/kestic_*.deb`), Plasma-Sitzung neu starten. Ein Test-Backup auf ein Test-Ziel mit mindestens zwei Snapshots (zweimal «Jetzt sichern» mit einer Änderung dazwischen); nie ein produktives Repository. Wiederherstellen nur in einen neuen Ordner oder in einen Testordner, nie über echte Daten.

- [x] **AC-M4-01-4** – wenn nur die Tastatur benutzt wird, dann lassen sich alle Snapshots wählen und Unterschiede, Durchsuchen, Wiederherstellen auslösen
  1. Kestic öffnen, mit Tab zur Tab-Leiste, mit den Pfeiltasten «Wiederherstellen» wählen, Enter.
  2. Mit Tab in «Aus welchem Backup?», mit den Pfeiltasten das Test-Backup wählen, Enter: rechts erscheinen seine Snapshots, neueste zuerst.
  3. Mit Tab in die Snapshot-Liste, mit Hoch/Runter jeden Snapshot einmal erreichen (Fokusrahmen sichtbar). Ein einziger Tab verlässt die Liste zum nächsten Bedienelement, Umschalt+Tab führt zurück auf denselben Snapshot (AC-M4-01-7).
  4. Rechtsklick auf einen Snapshot, die Taste dabei eine Sekunde halten: das Menü öffnet beim Drücken an der Zeigerposition; Esc schliesst es, auch mit dem Zeiger auf «Durchsuchen». Fünfmal auf verschiedenen Snapshots: das Menü öffnet jedes Mal (AC-M4-01-8).
  5. Auf einem Snapshot die Menütaste (oder Umschalt+F10) drücken, «Mit vorherigem vergleichen» wählen, Enter: die Unterschiede erscheinen.
  6. Zurück in die Snapshot-Liste, Enter auf einem Snapshot: die Ordnerliste öffnet sich (Durchsuchen).
  7. Umschalt+F10 auf einem Snapshot, «Wiederherstellen…», Enter: der Dialog öffnet mit «In neuen Ordner» vorausgewählt. Tab führt der Reihe nach über «In neuen Ordner» → «Wählen…» → «An ursprünglichen Ort» → «Abbrechen» → «Jetzt wiederherstellen» → ✕ (Schliessen-Knopf im Kopf) und wieder zum Anfang, ohne den Dialog zu verlassen; Umschalt+Tab umgekehrt. Esc schliesst ihn, der Fokus steht wieder in der Liste (AC-M4-05-27).
  8. Erwartet: jeder Schritt ohne Maus, jedes Bedienelement mit sichtbarem Fokus. Rückmeldung: «geht» oder der Schritt, an dem es hängt.
- [x] **AC-M4-03-3** – wenn nur die Tastatur benutzt wird, dann geht es per Ordnerliste in Unterordner und per Breadcrumb in jede übergeordnete Ebene zurück (keine Baumansicht zum Auf- und Zuklappen), und Einträge lassen sich zum Wiederherstellen markieren
  1. Einen Snapshot wie oben mit Enter zum Durchsuchen öffnen.
  2. Mit Tab in die Ordnerliste, mit Hoch/Runter einen Ordner wählen, Enter: er öffnet sich, der Breadcrumb wächst um ein Segment. Zwei Ebenen tief gehen, dort einen Eintrag wählen, Leertaste: das Kästchen wird gesetzt, unten steht «1 Element ausgewählt», «Auswahl wiederherstellen…» ist aktiv. In einem Ordner mit vielen Einträgen verlässt ein einziger Tab die Liste (AC-M4-01-7).
  3. Mit Tab bzw. Umschalt+Tab auf ein übergeordnetes Segment des Breadcrumbs, Enter: diese Ebene öffnet sich, die Markierung bleibt. So bis zur obersten Ebene. Es gibt keinen aufklappbaren Baum.
  4. «Auswahl aufheben», zurück auf die oberste Ebene des Snapshots, Ctrl+A (oder Klick auf das Kästchen im Tabellenkopf links von «Name»): alle Einträge sind markiert, das Kopf-Kästchen zeigt «alle», die Aktion heisst «Alles wiederherstellen…». Sie öffnet den Dialog «Snapshot wiederherstellen» wie «Wiederherstellen…» im Kontextmenü; Abbrechen. In einem Unterordner Ctrl+A: die Aktion heisst «Auswahl wiederherstellen…» (AC-M4-03-8, AC-M4-05-26).
  5. Breeze hell und dunkel (Systemeinstellungen → Farben & Designs → Globales Design): Breadcrumb-Segmente einmal gezeichnet, Hover und gedrückter Zustand gut lesbar.
  6. Rückmeldung: «geht» oder Schritt und Bildschirmfoto.
- [x] **Darstellung unter Breeze** – wenn das Hauptfenster auf dem Plasma-Desktop schmal gezogen wird (unter etwa 600 px), dann scheint keine andere Seite durch und kein weisser Kasten liegt über der Tab-Leiste unten; Fortschrittsbalken (Karte eines laufenden Backups) und Drehfelder (z. B. Aufbewahrung, Zeitplan) sehen aus wie vor M4, Ziffern nicht abgeschnitten
  1. Kestic öffnen, Fenster schmal ziehen, durch alle Tabs gehen, auch «Wiederherstellen».
  2. Fenster wieder breit ziehen; ein Backup starten und die Karte mit Fortschrittsbalken ansehen.
  3. Backup bearbeiten → Aufbewahrung und Zeitplan: Drehfelder mit zweistelligen Werten ansehen.
  4. Das Fenster langsam von breit nach schmal ziehen: Tab-Leiste und Spalten wechseln an derselben Breite; nie Tab-Leiste unten mit zwei Spalten. Knapp über dieser Breite einen Snapshot durchsuchen: kurze Namen (z. B. «david») stehen ungekürzt in der Ordnerliste (AC-M4-01-9).
  5. Rückmeldung: «sieht aus wie vorher» oder Bildschirmfoto der Abweichung.
- [x] **Exit-Kriterium** – Manuelle Abnahme: Restore aus einem echten Netzwerk-Ziel (z. B. NAS).
  1. Ein REST-Ziel auf dem NAS mit einem eigenen Test-Repository einrichten (nie das produktive Repository), ein kleines Test-Backup (z. B. ein Ordner `~/kestic-restore-test` mit einigen Dateien und einem Unterordner) zweimal sichern, dazwischen eine Datei ändern.
  2. Neuer Ordner: eine Datei und einen Ordner aus dem neueren Snapshot wählen, «Auswahl wiederherstellen…», «In neuen Ordner» lassen, «Jetzt wiederherstellen». Erwartet: alles unter `~/Wiederhergestellt/<Backup> <Datum> <Uhrzeit>`, Lauf in «Verlauf» mit Art «Wiederherstellen» und ohne Fehler oder Warnung, der restic-Befehl unter «Befehle» enthält `--overwrite never`.
  3. Originalort: in `~/kestic-restore-test` eine Datei ändern, sie aus dem älteren Snapshot wählen, «An ursprünglichen Ort», «Vorhandene Dateien: Nie überschreiben»: die Vorschau nennt die Datei «nicht überschrieben»; «Jetzt wiederherstellen», die Datei bleibt unverändert.
  4. Dasselbe mit «Immer»: die Vorschau warnt «1 Datei wird überschrieben. Das lässt sich nicht rückgängig machen.»; erst «Überschreiben und wiederherstellen» schreibt, danach hat die Datei den Inhalt aus dem Snapshot.
  5. Während einer Wiederherstellung (eine grössere Auswahl, damit sie lange genug läuft) «Jetzt sichern» auf demselben Ziel: beide laufen gleichzeitig. Die Meldung im Fenster zeigt das Icon zum Wiederherstellen (kein weisser Kasten, auch unter Breeze Dark) und eine Geschwindigkeit; der Plasma-Job zeigt eine Geschwindigkeit über 0 (AC-M4-05-29, AC-M4-05-30).
  6. Eine weitere Wiederherstellung starten und in der Meldung «Abbrechen»: sie zeigt neutral «Wiederherstellen abgebrochen» mit dem Stopp-Icon, nicht rot. Die Meldung mit ✕ schliessen und noch eine Wiederherstellung starten: die Meldung «stellt wieder her» mit «Abbrechen» erscheint wieder (AC-M4-05-29).
  7. Im Restore-Dialog «Wählen…» und im Dateidialog einen Netzwerkordner (z. B. `smb://…` unter «Netzwerk») wählen: das Ziel bleibt, der Dialog sagt «Netzwerkordner wie smb:// lassen sich nicht direkt wählen. Den Ordner zuerst einbinden oder einen lokalen Ordner wählen.» (AC-M4-05-28).
  8. Danach `~/kestic-restore-test`, `~/Wiederhergestellt` und das Test-Repository auf dem NAS von Hand löschen.
  9. Rückmeldung: «geht» je Schritt oder der Schritt, an dem es hängt.

## M5 Ziele und restic-Bereitstellung

Quelle: [verhalten/ziele.md](verhalten/ziele.md)

Vorbereitung für alle Punkte: `.deb` aus dem Abschluss-PR installieren (`just deb`, dann `sudo apt install ./target/debian/kestic_*.deb`), Plasma-Sitzung neu starten. Nur Test-Ziele und Test-Repositorys verwenden, nie ein produktives Repository. Das Exit-Kriterium «Ziele Lokal, REST, SFTP, S3 getestet; übrige über generisches Formular» belegen die Integrationstests in `just verify`.

- [x] **Exit-Kriterium** – Auf TUXEDO ohne System-restic: Kestic lädt restic geprüft herunter und sichert.
  1. Das System-restic für den Test entfernen: `sudo apt remove restic` (danach `which restic` ohne Ausgabe). Ein vorhandenes `~/.local/share/kestic/restic` vorher wegschieben: `mv ~/.local/share/kestic/restic ~/kestic-restic-backup` (falls vorhanden).
  2. Kestic öffnen. Erwartet: die Meldung «restic nicht gefunden; mindestens 0.18.0 erforderlich» mit «restic herunterladen»; vor dem Klick fragt Kestic nichts im Netz an.
  3. «restic herunterladen» klicken. Erwartet: in «Kestic einrichten» → «restic» erscheinen die Schritte (herunterladen, prüfen, installieren) mit Fortschrittsbalken und «Abbrechen»; danach «Quelle: Automatisch (Von Kestic verwaltet)», die Version des neuesten restic-Releases und «Programm: ~/.local/share/kestic/restic».
  4. Im Terminal: `~/.local/share/kestic/restic version` nennt dieselbe Version; `ls -l ~/.local/share/kestic/` zeigt `restic` mit `-rwxr-xr-x` und keine `.restic-download-*`-Datei.
  5. Ein Test-Backup (z. B. ein Ordner `~/kestic-m5-test` mit einigen Dateien) auf ein lokales Test-Ziel anlegen und «Jetzt sichern». Erwartet: der Lauf endet ohne Fehler; unter «Verlauf» → Lauf → «Befehle» steht `/home/<Benutzer>/.local/share/kestic/restic` als Programm.
  6. Aufräumen: `sudo apt install restic`, gegebenenfalls `mv ~/kestic-restic-backup ~/.local/share/kestic/restic` zurück; Test-Backup, Test-Ziel und `~/kestic-m5-test` löschen. In «Kestic einrichten» → «restic» zeigt «Vorhanden:» danach beide Versionen.
  7. Rückmeldung: «geht» je Schritt oder der Schritt, an dem es hängt, mit Bildschirmfoto.
- [x] **Exit-Kriterium** – Manuelle Abnahme: echtes Netzwerk-Ziel (z. B. NAS) (REST oder SFTP).
  1. Auf dem NAS ein leeres Test-Verzeichnis anlegen, das per SSH erreichbar ist (z. B. `/volume1/kestic-m5-test`), und prüfen, dass `ssh <Benutzer>@<NAS>` mit dem SSH-Schlüssel ohne Passwort anmeldet.
  2. «Ziel hinzufügen» → «NAS / Server per SSH»: Host, Port, Benutzer und Pfad eintragen, «Verbindung testen». Erwartet: kennt Kestic den Server noch nicht (weder in `~/.ssh/known_hosts` noch in `~/.local/share/kestic/known_hosts`), erscheint «Diesem Server vertrauen?» mit Server, Schlüsseltyp und Fingerprint. Den Fingerprint mit dem auf dem NAS vergleichen (`ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` auf dem NAS), «Server vertrauen». Danach «Erreichbar».
  3. «Weiter», ein Repository-Passwort wählen, anlegen. Ein Test-Backup (`~/kestic-m5-test`) auf dieses Ziel anlegen und «Jetzt sichern». Erwartet: der Lauf endet ohne Fehler; `~/.ssh/known_hosts` ist unverändert (`ls -l --time-style=full-iso ~/.ssh/known_hosts` vor und nach dem Test vergleichen).
  4. Auf dem NAS den SSH-Dienst kurz stoppen oder das Netzwerkkabel des Laptops ziehen und «Jetzt sichern». Erwartet: nach spätestens 15 Sekunden «Ziel nicht erreichbar», kein Lauf mit restic-Fehlertext. Danach den Dienst wieder starten bzw. das Kabel einstecken.
  5. Ziel bearbeiten: den Host durch die IP-Adresse des NAS ersetzen, «Verbindung testen». Erwartet: erneut «Diesem Server vertrauen?» (anderer Name), nach dem Vertrauen «Erreichbar», Speichern ohne weitere Rückfrage; das nächste «Jetzt sichern» findet seinen vorherigen Snapshot (im Restore-Tab erscheinen beide Snapshots unter demselben Backup).
  6. Darstellung unter Breeze hell und dunkel: im Schritt «Ziel-Typ» und in der Laufwerksliste (USB-Stick einstecken, «Externes Laufwerk / USB») ist der Titel jeder Zeile nicht kleiner als die Zeile darunter, und das Symbol der gewählten Zeile bleibt erkennbar.
  7. Aufräumen: Test-Backup und Ziel in Kestic entfernen («Aus Kestic entfernen…»), das Test-Verzeichnis auf dem NAS und `~/kestic-m5-test` von Hand löschen.
  8. Rückmeldung: «geht» je Schritt oder der Schritt, an dem es hängt, mit Bildschirmfoto.

## M6 Onboarding und Sicherheit

Quelle: [verhalten/schluessel.md](verhalten/schluessel.md), [verhalten/oberflaeche.md](verhalten/oberflaeche.md), [verhalten/plattform-und-qualitaet.md](verhalten/plattform-und-qualitaet.md)

- [x] **AC-M6-01-7** – wenn er das erste Backup «Home → externe Disk» einrichtet, dann gelingt das ohne Hilfe in höchstens 5 Schritten. Geprüft auf `m6.127` (nach #460, #464, #465): Home → externes Laufwerk in ≤ 5 Schritten.
- [x] **AC-M6-08-1** – wenn der Abschnitt «Bedrohungsmodell» gelesen wird, dann nennt er als akzeptiert, dass Prozesse desselben Benutzers Secrets lesen (Secret Service, `kestic secret get`, `/proc/<pid>/environ`), und als Risiken mit Gegenmassnahme Kit-Datei (F8) und Export-Script ohne Secrets (F16). Bedrohungsmodell durch den Maintainer gelesen und bestätigt.
- [x] **AC-M6-08-2** – wenn der Abschnitt «Bedrohungsmodell» gelesen wird, dann beschreibt er Angreifermodell, Grenzen (Root, physischer Zugriff) und eine Bewertung je Risiko. Bedrohungsmodell durch den Maintainer gelesen und bestätigt.
- [x] **AC-M6-09-2** – wenn der Test die Fokuskette per simuliertem Tab durchläuft, dann erreicht er jedes aktivierbare Element genau einmal in sichtbarer Reihenfolge, und Enter bzw. Leertaste lösen es aus. Live auf TUXEDO OS 24.04 / Plasma 6.6 abgenommen.
- [x] **AC-M6-09-3** – wenn der Test für jedes aktivierbare Element `Accessible.name` ausliest, dann ist er nicht leer, und Statusinformationen sind neben der Farbe auch als Text oder Icon vorhanden. Live auf TUXEDO OS 24.04 / Plasma 6.6 abgenommen.
- [x] **AC-M6-09-6** – wenn `ACCESSIBILITY.md` gelesen wird, dann nennt sie nichts als geprüft, was weder ein AC noch die manuelle Abnahme belegt. Durch den Maintainer geprüft und bestätigt.
- [x] **AC-M6-09-7** – wenn jeder MVP-Screen in Breeze Hoher Kontrast und mit einem RTL-Gebietsschema von Hand angesehen wird, dann bleibt jede Beschriftung lesbar und nicht abgeschnitten, und Statusinformationen sind auch ohne Farbe erkennbar. Live auf TUXEDO OS 24.04 / Plasma 6.6 (Breeze Hoher Kontrast und `LANGUAGE=ar`) abgenommen.
- [x] **AC-M6-23-5** – wenn das `.deb` in Discover auf TUXEDO OS geöffnet wird, dann zeigen Name «Kestic», Entwickler, Lizenz, Icon und Screenshots. Auf TUXEDO OS 24.04 / Plasma 6.6 geprüft: `net.daester.Kestic.metainfo.xml` liegt im `.deb` und besteht `appstreamcli validate`; bei einzelnen lokalen `.deb`-Dateien zeigt Discover Metadaten aus `DEBIAN/control` (reiche AppStream-/Screenshot-Darstellung in Discover erfordert DEP-11-Repository-Metadaten, nach MVP in #276).
- [x] **AC-M6-24-1** – wenn der UX-Review durchgeführt ist, dann gibt es je Prüfsicht einen Bericht mit Befunden (Screen oder Ablauf, Problem, HIG-Verweis, Vorschlag, Gruppe). UX-Review-Berichte für alle Prüfsichten abgeschlossen.
- [x] **AC-M6-36-13** – wenn sich der Benutzer auf dem Referenzsystem während eines laufenden Backups auf ein SFTP- oder REST-Ziel abmeldet und wieder anmeldet, dann steht der Lauf als `unterbrochen` im Verlauf, am Ziel liegt keine Sperre dieses Rechners, und das Backup startet danach wieder. Live auf `m6` (`928806b9`, nach #482 und #485) geprüft: Plasma-Abmeldung während aktivem SFTP-Backup räumt sauber auf (Exit 130, keine veralteten Sperren auf dem NAS), Verlauf zeigt «Unterbrochen, weil Kestic beendet wurde», Folgeläufe laufen sauber durch.
- [x] **AC-M6-41-11** – wenn die fünf Abläufe aus AC-M6-24-1 (b) und das Tray-Menü mit Orca am Desktop bedient werden, dann liest Orca Namen, Status und Fehler wie in AC-M6-41-1 bis -10, und der Titel des Tray-Eintrags enthält den Gesamtstatus. Orca-Durchlauf der fünf Kernabläufe und des Systemabschnitt-Statustitels live auf Plasma 6.6 abgenommen.
- [x] **Exit-Kriterium** – neuer Rechner mit Wiederherstellungs-Kit, echtes Ziel (ein zweiter Rechner oder ein frischer Benutzer richtet Kestic mit dem Wiederherstellungs-Kit gegen ein echtes Ziel ein, übernimmt die Backups und stellt eine Datei wieder her). Live gegen ein echtes Synology-SFTP-Ziel abgenommen: mit Wiederherstellungs-Kit neu verbunden, Backups übernommen und 621'041 Dateien sauber wiederhergestellt.

## M7 Updates, Hilfe und Pflege

Quelle: [verhalten/plattform-und-qualitaet.md](verhalten/plattform-und-qualitaet.md)

- [x] **AC-M6-13-6** – *Gegeben* ein Mensch ohne restic-Kenntnisse, *wenn* er mit dem Handbuch allein ein Backup einrichtet und eine Datei wiederherstellt, *dann* (a) findet er die Antworten ohne weitere Hilfe. Live auf `v0.7.0-m7.37` (`9620ebdd`) unter TUXEDO OS 24.04 / Plasma 6.6 (TUXEDO Dark) abgenommen: `F1` / `☰ → Handbuch` öffnet das gebündelte Offline-Handbuch, Navigation/Scrollspy/Theme/relative Links und kontextuelle Fehler-Hilfelinks (`troubleshooting/index.html#destination_unreachable`) funktionieren; zudem live Stichproben zu Upgrade-APT-Quelle (`kestic.sources`), einheitlicher Snapshot-Liste inkl. Löschen, TUXEDO-Dark-Kontrast, stündlichem Zeitplan, Passwortwechsel, Wiederherstellungs-Kit auf Wechselmedium, Diagnose-Export (`0600`, `StrictHostKeyChecking` intakt), «Befehl anzeigen» und Restore bestanden.
- [x] **AC-M7-276-7** – *Gegeben* ein echtes Voll-Release mit signiertem APT-Repository auf GitHub Pages `/apt/` auf TUXEDO OS / Plasma, *wenn* das `.deb` installiert, die APT-Quelle eingerichtet und KDE Discover bzw. `apt update` ausgeführt wird, *dann* (a) zeigt Discover Name «Kestic», Entwickler, Lizenz `GPL-3.0-or-later`, Icon, Screenshots und Release-Notes, und (b) erkennt `apt upgrade` / Discover Folge-Releases automatisch *(Prüfung nach Veröffentlichung von `v0.7.0`, Teil (b) mit dem ersten Folge-Release)*.
  - [x] **Teil (a):** Auf `v0.7.0` live auf TUXEDO OS / Plasma geprüft (Upgrade `0.7.0~m7.37-1 → 0.7.0-1`): `apt update` / `apt policy kestic` ohne Signaturwarnung, Discover zeigt Name, Entwickler, Lizenz `GPL-3.0-or-later`, Icon, Screenshots und Release-Notes.
  - [x] **Teil (b):** Live am 2026-12-14 geprüft (`apt upgrade` von `0.7.1-1` auf `0.7.1~next.15+3.g0dacbc0-1` über `/apt/` erfolgreich).
  1. Nach dem Voll-Release `v0.7.0` im Terminal `sudo apt update` und `apt policy kestic` ausführen; prüfen, dass keine Signaturwarnung erscheint und `https://swissbite.github.io/kestic/apt` gelistet ist.
  2. KDE Discover öffnen und «Kestic» aufrufen; prüfen, dass Name, Entwickler, Lizenz `GPL-3.0-or-later`, Icon, Screenshots und Release-Notes angezeigt werden.
  3. Beim nächsten Voll-Release (z. B. `v0.7.1`) prüfen, dass `apt upgrade` bzw. Discover das Update automatisch anbietet.

## M8 – Snapshot/Ziel schreibgeschützt einhängen (`restic mount` / FUSE, #552)

Quelle: [verhalten/wiederherstellen.md](verhalten/wiederherstellen.md)

- [x] **AC-M8-552-real** – *Gegeben* ein TUXEDO OS / Plasma-System mit `fuse3`, *wenn* ein Snapshot über «Als Ordner einhängen…» eingehängt wird, *dann* (a) hängt `restic mount` das Ziel unter `$XDG_RUNTIME_DIR/kestic/mounts/<dest-id>` (`0700`) ein, (b) öffnet «Ordner öffnen» Dolphin direkt im Snapshot-Ordner (schreibgeschützt), und (c) räumt «Aushängen», «Kestic beenden…» bzw. das Abmelden der Plasma-Session den Mount sauber ohne verbleibende Locks ab. Live auf TUXEDO OS / Plasma 6.6 mit `fuse3` (2026-12-15/16) durch den Maintainer abgenommen: schreibgeschützter `restic mount` unter `$XDG_RUNTIME_DIR/kestic/mounts/<dest-id>` (`0700`), Dolphin öffnet `snapshots/` und Snapshot-Ordner, sauberes Aushängen, EBUSY-Bestätigungsdialog zum erzwungenen Aushängen (#625) und hervorgehobener Button «Im Ordner öffnen» (#627).
