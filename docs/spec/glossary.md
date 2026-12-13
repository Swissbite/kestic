# Glossar

Verbindliche Begriffe für UI, Spec und Code. Nicht verwenden: «Profil», «Job», «Ignore», «Advanced-Modus».

| UI (DE) | UI (EN) | Code | restic |
| --- | --- | --- | --- |
| Ziel | Destination | `Destination` | Repository |
| Backup | Backup | `Backup` | Snapshot-Reihe, erkannt am Tag `kestic:<backup-id>` |
| Quelle | Source | `Source` | Backup-Pfad |
| Ausschluss-Regeln | Exclude rules | `ExcludeRules` | `--exclude`, `--iexclude`, `--exclude-file`, `--exclude-caches`, `--exclude-if-present`, `--exclude-larger-than`, `--one-file-system` |
| Zeitplan | Schedule | `Schedule` | – |
| Laufbedingungen | Run conditions | `RunConditions` | – |
| Aufbewahrung | Retention | `RetentionPolicy` | `forget --keep-*` |
| Wartung | Maintenance | `maintenance`, `RunKind::Maintenance`, `MaintenanceSchedule` | `prune`, `check` |
| Lauf | Run | `Run` | ein restic-Aufruf bzw. eine Folge (backup → forget) |
| Snapshot | Snapshot | `ResticSnapshot`, `SnapshotId` | Snapshot (auch Name des zweiten Hauptbereichs der Navigation; darin liegen Durchsuchen, Suchen, Vergleichen, Wiederherstellen und Löschen) |
| Wiederherstellen | Restore | `RunKind::Restore` | `restore`: Dateien oder Ordner aus einem Snapshot zurückholen; Standardziel ist ein neuer Ordner, Originalort und nicht leerer Ordner nur mit Vorschau (F5) |
| Vorschau | Preview | `SnapshotQueryKind::RestorePreview` | `restore --dry-run`: zeigt vor dem Wiederherstellen, welche Dateien neu, überschrieben, nicht überschrieben oder unverändert wären; ändert nichts. Beim Standardziel (neuer, leerer Ordner) läuft kein `restore --dry-run`, die Vorschau liefert nur Zielvorschlag und Prüfung |
| Vergleichen | Compare | `SnapshotQueryKind::Diff` | `diff`: Unterschiede zwischen zwei Snapshots (FR-07) |
| Wiederherstellungs-Kit | Recovery kit | `keys::recovery_kit`, `RecoveryKitState`, `ActiveRecoveryKit` | zusätzlicher Key (`key add`) |
| Hintergrunddienst | Background service | `daemon` | – |
| einrichten | Configure / Set up | – | – (nur für die Einstellungen von Kestic: «Kestic einrichten…», «Tastenkürzel einrichten…»; Backups und Ziele werden **angelegt**: «Erstes Backup anlegen», «Noch keine Ziele angelegt») |
| Übersicht | Overview | – (Screen) | – |
| Verlauf | History | `RunHistory` | – (Lauf-Historie, FR-18) |
| Aufräumen | Clean up | `MaintenanceSchedule::prune` | `prune` |
| Prüfen | Verify | `MaintenanceSchedule::check` | `check` |
| Nicht zugeordnet | Unassigned | – | Snapshots ohne eindeutigen Kestic-Tag (FR-36) |
| Wartet | Waiting | Status `ausstehend` | – (UI-Wort für `ausstehend`) |
| Ausnahme | Exception | `ExcludeRule::Negated` | `!`-Negation in Ausschluss-Regeln |
| Entfernen | Remove | – | nur aus der Kestic-Konfiguration nehmen; Daten im Ziel bleiben (FR-56) |
| Löschen | Delete | – | Daten im Ziel vernichten (Snapshots, FR-48 «Gefahrenbereich») |
| Gefahrenbereich | Danger Zone | – | abgesetzter Bereich für Löschen (FR-48) |
| Sperre | Lock | – | restic-Lock (Exit 11, FR-19) |
| Dateien durchsehen (Suche) | Looking through files | `RunProgressPhase::Scanning` | Phase eines Backup-Laufs, in der restic noch Dateien findet (`seconds_remaining` fehlt); keine Prozentzahl |
| Fortschrittsanzeige | Progress view | – | Eintrag im Plasma-Benachrichtigungsbereich (FR-53) |
| Passwortspeicher | Password store | `SecretStore` | Secret Service / KWallet |
| Backup-Passwort | Backup password | – | Repository-Passwort für das Backup (in den Key-Stories auch «Alltags-Passwort» genannt) |
| Gespeichertes Passwort | Saved password | `SecretKind::Repo` | Repository-Passwort, das Kestic im Passwortspeicher hält (nicht «stored password») |
| Systemabschnitt | System Tray | – | Plasma-Bereich für Status-Symbole (StatusNotifierItem), in dem der Kestic-Tray-Eintrag erscheint |
| Expertenmodus | Expert mode | `expert_mode` | – (ein einziger Schalter; Darstellungsart in-place; E16, K2). Einzige Definition, die Glossar, K2, die Frage beim Einschalten und «Kestic einrichten» wörtlich nennen: «restic-Syntax, restic-Begriffe, IDs und Tags, Expertenoptionen» |
| Shell-Umgebung | Shell environment | `shell_environment` | `RESTIC_REPOSITORY`, `RESTIC_PASSWORD_COMMAND` und die Backend-Variablen eines Ziels als `export`-Zeilen nach einer Kommentarzeile (für eine eigene, neue Terminal-Sitzung) und einer Zeile `unset` für die Variablen, die Kestic für alle Ziel-Arten leert; Secrets über `kestic secret get` (FR-34, NFR-02) |
| Metadaten-Snapshot | Metadata snapshot | `meta_snapshot`, `MetaDocument`, `RunKind::Meta` | Snapshot mit Tag `kestic-meta:<backup-id>` (E10, FR-49) |
| Übernehmen | Take over | `adopt`, `AdoptionCandidate`, `Backup::adopted_from` | `tag --remove … --add …` (bekanntes Backup eines anderen Rechners übernehmen, FR-49) |
| überfällig | overdue | `is_overdue` | – (zwei Termine des Zeitplans ohne erfolgreichen Lauf verpasst; Anzahl einstellbar) |
| verwaist | orphaned | – | Snapshots mit Tag `kestic:<id>`, deren Backup-ID weder in der Config noch in einem Metadaten-Snapshot des Ziels vorkommt (eine Definition für FR-49, M4, M6) |
| Lauf-Arten | Run kinds | `RunKind` (einziger Bezeichner im Code; UI-Wörter: Backup, Wartung, Wiederherstellen, Metadaten) | `Backup` (backup → forget), `Maintenance` (offene forget → prune → check), `Restore`, `Meta` (Metadaten-Snapshot); Regeln [domain-model.md](domain-model.md) (P38) |
| Wartungslauf | Maintenance run | `Run` (Art `Maintenance`) | Lauf auf einem Ziel: offene `forget` → `prune` → `check` |
| restic-Quelle | restic source | `ResticProvider` | – (Automatisch / System / Von Kestic verwaltet / Eigener Pfad; «Automatisch» = System-restic ab 0.18.0, sonst das von Kestic verwaltete) |
| Von Kestic verwaltet | Managed by Kestic | `ResticProvider::AppManaged` | offizielles restic-Release, das Kestic unter `~/.local/share/kestic/` ablegt und aktualisiert (in der Spec auch «App-verwaltet») |
